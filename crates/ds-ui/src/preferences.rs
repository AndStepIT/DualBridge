use ds_bridge::BridgeConfig;

pub fn read(text: &str) -> BridgeConfig {
    let mut cfg = BridgeConfig::default();
    for (key, value) in text.lines().filter_map(|s| s.split_once('=')) {
        match key {
            "auto_attach" => cfg.auto_attach = value != "false",
            "restore_audio" => cfg.restore_audio = value != "false",
            "hide_bt" => cfg.hide_bt = value != "false",
            "audio_haptics" => cfg.audio_haptics = value == "true",
            "impact_strength" => {
                if let Ok(v @ 0..=200) = value.parse::<u8>() {
                    cfg.impact_strength = v;
                }
            }
            "mix_rumble" => cfg.mix_rumble = value != "false",
            "rumble_strength" => {
                if let Ok(v @ 50..=200) = value.parse::<u8>() {
                    cfg.rumble_strength = v;
                }
            }
            "audio_app" if !value.is_empty() => cfg.audio_app = Some(value.into()),
            "gain" => {
                if let Ok(gain) = value.parse::<f32>() {
                    if (0.2..=4.0).contains(&gain) {
                        cfg.gain = gain;
                    }
                }
            }
            _ => {}
        }
    }
    cfg
}

pub fn encode(cfg: &BridgeConfig) -> String {
    format!(
        "auto_attach={}\nrestore_audio={}\nhide_bt={}\naudio_haptics={}\naudio_app={}\ngain={}\nmix_rumble={}\nrumble_strength={}\nimpact_strength={}\n",
        cfg.auto_attach,
        cfg.restore_audio,
        cfg.hide_bt,
        cfg.audio_haptics,
        cfg.audio_app
            .as_ref()
            .map(|p| p.to_string_lossy())
            .unwrap_or_default(),
        cfg.gain,
        cfg.mix_rumble,
        cfg.rumble_strength,
        cfg.impact_strength
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impacts_are_independent_of_game_rumble_and_gain() {
        let mut cfg = read("audio_haptics=true\ngain=1\nrumble_strength=75\n");
        assert_eq!(cfg.impact_strength, 100);
        for value in [0, 60, 200] {
            cfg.impact_strength = value;
            let saved = read(&encode(&cfg));
            assert_eq!(saved.impact_strength, value);
            assert_eq!(saved.rumble_strength, 75);
            assert_eq!(saved.gain, 1.);
        }
        assert_eq!(read("impact_strength=201\n").impact_strength, 100);
    }

    #[test]
    fn mixing_is_available_with_existing_game_filters_and_strength_is_saved() {
        let mut cfg = read("audio_haptics=true\naudio_app=C:\\GTA5_Enhanced.exe\n");
        assert!(cfg.mix_rumble && cfg.rumble_strength == 100);
        cfg.rumble_strength = 145;
        cfg.mix_rumble = false;
        let restored = read(&encode(&cfg));
        assert_eq!(cfg.audio_app, restored.audio_app);
        assert!(!restored.mix_rumble && restored.rumble_strength == 145);
        assert_eq!(read("rumble_strength=255\n").rumble_strength, 100);
    }

    #[test]
    fn specific_game_survives_restart_without_a_pid() {
        let cfg = read("audio_haptics=true\naudio_app=C:\\Игры\\Demo = 1\\Game.exe\n");
        let saved = read(&encode(&cfg));
        assert_eq!(
            saved.audio_app.unwrap().to_string_lossy(),
            r"C:\Игры\Demo = 1\Game.exe"
        );
        assert!(read("audio_haptics=true\n").audio_app.is_none());
    }

    #[test]
    fn legacy_preferences_never_start_capture() {
        let cfg = read("auto_attach=false\r\nrestore_audio=false\r\ngain=NaN\r\n");
        assert!(!cfg.auto_attach && !cfg.restore_audio);
        assert!(!cfg.audio_haptics);
        assert!(cfg.hide_bt);
        assert_eq!(cfg.gain, 2.);
    }

    #[test]
    fn save_live_audio_and_hide_settings_together() {
        let text = encode(&BridgeConfig {
            auto_attach: true,
            restore_audio: false,
            hide_bt: false,
            audio_haptics: true,
            gain: 1.7,
            ..Default::default()
        });
        let cfg = read(&text);
        assert!(cfg.auto_attach && cfg.audio_haptics);
        assert!(!cfg.hide_bt && !cfg.restore_audio);
        assert_eq!(cfg.gain, 1.7);
    }
}
