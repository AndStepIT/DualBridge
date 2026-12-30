use ds_proto::haptics::HAPTIC_RATE;
use std::f32::consts::TAU;

// Compare the simultaneous onset of a low-mid thud and a brighter contact
// sound before the 210 Hz bass filter can remove them. Only energy and
// timing are used. Other short, broadband sounds can also trigger a pulse.
const WINDOWS_PER_SEC: u32 = 200;
const HOLD: u8 = 29; // 145 ms: avoid a second hit from the same contact
const PULSE: u32 = HAPTIC_RATE * 85 / 1000;

#[derive(Default)]
struct Channel {
    lp: [f32; 6],
    energy: [f32; 4],
}

impl Channel {
    fn push(&mut self, x: f32, a: &[f32; 6]) {
        let x = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
        let s = &mut self.lp;
        s[0] += a[0] * (x - s[0]);
        s[1] += a[1] * (x - s[0] - s[1]);
        s[2] += a[2] * (x - s[2]);
        s[3] += a[3] * (x - s[2] - s[3]);
        s[4] += a[4] * (x - s[4]);
        s[5] += a[5] * (x - s[5]);
        for (sum, v) in self.energy.iter_mut().zip([s[1], s[3], s[4], s[5] - s[4]]) {
            *sum += v * v;
        }
    }
}

#[derive(Default)]
struct Detector {
    background: [f32; 2],
    recent: [[f32; 2]; 4],
    cooldown: u8,
    pending: u8,
    peak: [f32; 2],
    balance: [f32; 2],
    attenuation: f32,
}

impl Detector {
    // Measured in 5 ms blocks, independent of the WASAPI buffer size.
    fn update(&mut self, bands: [f32; 4], balance: [f32; 2]) -> Option<Hit> {
        let [mid, edge, low, upper] = bands;
        let mut contrast = [0.; 2];
        for (i, value) in [mid, edge].into_iter().enumerate() {
            let recent = self.recent.iter().map(|v| v[i]).fold(f32::MAX, f32::min);
            let floor = [0.0005, 0.0002][i];
            contrast[i] = value / self.background[i].max(recent).max(floor);
            self.background[i] += 0.06 * (value - self.background[i]);
        }
        self.recent.rotate_left(1);
        self.recent[3] = [mid, edge];

        // Reduce sustained upper-bass buzz (e.g. voiced dialogue). Preserve
        // the low engine band and avoid riding the gain on individual hits.
        let upper_share = ((upper / (low + 0.0006) - 0.60) * 2.2).clamp(0., 1.);
        let sustained = ((self.background[0] - 0.003) / 0.005).clamp(0., 1.);
        self.attenuation += 0.07 * (0.68 * upper_share * sustained - self.attenuation);

        self.cooldown = self.cooldown.saturating_sub(1);
        if self.cooldown == 0
            && contrast[0].min(contrast[1]) > 1.62
            && contrast[0].max(contrast[1]) > 2.1
            && mid > 0.0008
            && edge > 0.00035_f32.max(0.095 * mid)
            && low < 2.7 * mid
        {
            self.cooldown = HOLD;
            self.pending = 3;
            self.peak = [0.; 2];
        }
        if self.pending == 0 {
            return None;
        }
        // Start on the first 5 ms window. The following two refine the
        // strength of that same pulse without restarting its oscillator.
        if mid >= self.peak[0] {
            self.balance = balance;
        }
        self.peak = [self.peak[0].max(mid), self.peak[1].max(edge)];
        self.pending -= 1;
        let [body, bright] = self.peak;
        let power = ((body * bright).sqrt() / 0.007).sqrt().min(1.08);
        let texture = ((bright / body - 0.12) / 0.55).clamp(0., 1.);
        let amplitude = self.balance.map(|pan| 0.18 * power * pan);
        Some(Hit {
            amplitude,
            target: amplitude,
            texture,
            phase: 0.,
            age: 1,
        })
    }
}

struct Hit {
    amplitude: [f32; 2],
    target: [f32; 2],
    texture: f32,
    phase: f32,
    age: u32,
}

impl Hit {
    fn next(&mut self) -> [f32; 2] {
        let t = self.age as f32 / HAPTIC_RATE as f32;
        self.age += 1;
        // A short, brighter initial tap followed by a softer low-frequency tail.
        let phase = TAU * t;
        self.phase += TAU * (63. + 24. * self.texture) / HAPTIC_RATE as f32;
        let body = self.phase.sin();
        let tap = (phase * 155.).sin() * (-90. * t).exp();
        let envelope = (-35. * t).exp() * ((0.085 - t) * 100.).clamp(0., 1.);
        let value = envelope * (0.87 * body + (0.12 + 0.32 * self.texture) * tap);
        for (amp, target) in self.amplitude.iter_mut().zip(self.target) {
            *amp += 0.25 * (target - *amp);
        }
        self.amplitude.map(|amp| amp * value)
    }
}

pub(super) struct Impacts {
    rate: u32,
    phase: u32,
    frames: u32,
    alpha: [f32; 6],
    channels: [Channel; 2],
    detector: Detector,
    hit: Option<Hit>,
}

impl Impacts {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            phase: 0,
            frames: 0,
            alpha: [190., 850., 1500., 5200., 90., 350.]
                .map(|hz| 1. - (-TAU * hz / rate as f32).exp()),
            channels: Default::default(),
            detector: Detector::default(),
            hit: None,
        }
    }

    pub fn analyze(&mut self, frame: [f32; 2]) {
        for (channel, x) in self.channels.iter_mut().zip(frame) {
            channel.push(x, &self.alpha);
        }
        self.frames += 1;
        self.phase += WINDOWS_PER_SEC;
        if self.phase < self.rate {
            return;
        }
        self.phase -= self.rate;
        let [l, r] = self
            .channels
            .each_mut()
            .map(|c| std::mem::take(&mut c.energy));
        let bands = std::array::from_fn(|i| ((l[i] + r[i]) / (2 * self.frames) as f32).sqrt());
        self.frames = 0;
        let energy = [l[0] + l[1], r[0] + r[1]];
        let max = energy[0].max(energy[1]).max(f32::EPSILON);
        let balance = energy.map(|e| (e / max).sqrt());
        if let Some(hit) = self.detector.update(bands, balance) {
            if let Some(active) = &mut self.hit {
                active.target = hit.amplitude;
                active.texture = hit.texture;
            } else {
                self.hit = Some(hit);
            }
        }
    }

    pub fn render(&mut self, bass: [f32; 2], strength: f32) -> [f32; 2] {
        let gain = 1. - self.detector.attenuation * strength.min(1.);
        let pulse = if let Some(hit) = &mut self.hit {
            let sample = hit.next();
            if hit.age >= PULSE {
                self.hit = None;
            }
            sample
        } else {
            [0.; 2]
        };
        std::array::from_fn(|i| bass[i] * gain + pulse[i] * strength)
    }
}
