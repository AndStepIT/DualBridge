//! Two indexed draws (opaque and clear caps) into a multisample target. A static controller
//! costs one textured quad even if other widgets are repainting.
use super::{model, Pose};
use eframe::{
    egui,
    glow::{self, HasContext},
};
use glam::{vec2, vec3, Mat4, Vec2};

pub struct Renderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vertices: glow::Buffer,
    indices: glow::Buffer,
    count: i32,
    opaque: i32,
    maps: glow::Texture,
    target: glow::Framebuffer,
    color: glow::Renderbuffer,
    resolve: glow::Framebuffer,
    samples: i32,
    depth: glow::Renderbuffer,
    texture: glow::Texture,
    id: egui::TextureId,
    size: [i32; 2],
    last: Option<Pose>,
}

unsafe fn program(gl: &glow::Context) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, source) in [
        (glow::VERTEX_SHADER, include_str!("model.vert")),
        (glow::FRAGMENT_SHADER, include_str!("model.frag")),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            gl.delete_program(program);
            return Err(log);
        }
        gl.attach_shader(program, shader);
        gl.delete_shader(shader);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(log);
    }
    Ok(program)
}

fn resolution(size: Vec2) -> [i32; 2] {
    // MSAA handles geometric edges. Oversample the shader for printed
    // markings and specular highlights, with a cap for large displays.
    let factor = (1536. / size.max_element()).min(1.5);
    (size * factor).round().max(Vec2::ONE).as_ivec2().to_array()
}

fn half_extent(yaw: f32, pitch: f32) -> Vec2 {
    // Conservative envelopes of the shoulder, grip and tip sections.
    // The projected vertical span peaks between front and side views.
    let x = yaw.cos().abs();
    let z = yaw.sin().abs();
    let mut bounds = vec2(443., 309.);
    for (width, height, depth) in [(333., 303., 136.), (432., 246., 182.), (397., 296., 172.)] {
        let span = vec2(
            width * x + depth * z,
            height * pitch.cos().abs() + (width * z + depth * x) * pitch.sin().abs(),
        );
        bounds = bounds.max(span + Vec2::splat(4.));
    }
    bounds
}

impl Renderer {
    pub fn new(frame: &mut eframe::Frame) -> Result<Self, String> {
        let gl = frame.gl().ok_or("OpenGL недоступен")?;
        let mesh = model::Mesh::load()?;
        let pixels = model::textures()?;
        // SAFETY: eframe makes the context current during update. All GL
        // resources stay on this thread. The packed layout is verified by model::Mesh.
        unsafe {
            let program = program(gl)?;
            let maps = gl.create_texture()?;
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(maps));
            gl.tex_image_3d(
                glow::TEXTURE_2D_ARRAY,
                0,
                glow::RGBA8 as i32,
                model::MAP_SIZE,
                model::MAP_SIZE,
                model::MAPS,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                Some(&pixels),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D_ARRAY,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR_MIPMAP_LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D_ARRAY,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.generate_mipmap(glow::TEXTURE_2D_ARRAY);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            let vertices = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertices));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, mesh.vertices(), glow::STATIC_DRAW);
            for (i, (size, kind, normalized, offset)) in [
                (4, glow::SHORT, true, 0), // position, visibility
                (3, glow::BYTE, true, 8),
                (4, glow::BYTE, true, 12),
                (2, glow::UNSIGNED_SHORT, true, 16),
                (4, glow::UNSIGNED_BYTE, false, 20), // joint, material, layer, cap
            ]
            .into_iter()
            .enumerate()
            {
                gl.enable_vertex_attrib_array(i as u32);
                gl.vertex_attrib_pointer_f32(
                    i as u32,
                    size,
                    kind,
                    normalized,
                    model::STRIDE as i32,
                    offset,
                );
            }
            let indices = gl.create_buffer()?;
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(indices));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                mesh.indices(),
                glow::STATIC_DRAW,
            );
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::LINEAR as i32);
            }
            for p in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::CLAMP_TO_EDGE as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let target = gl.create_framebuffer()?;
            let depth = gl.create_renderbuffer()?;
            let color = gl.create_renderbuffer()?;
            let resolve = gl.create_framebuffer()?;
            let samples = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(1, 4);
            let id = frame.register_native_glow_texture(texture);
            Ok(Self {
                program,
                vao,
                vertices,
                indices,
                count: mesh.count,
                opaque: mesh.opaque,
                samples,
                color,
                resolve,
                maps,
                target,
                depth,
                texture,
                id,
                size: [0, 0],
                last: None,
            })
        }
    }

    pub fn draw(
        &mut self,
        gl: &glow::Context,
        pose: Pose,
        size: Vec2,
    ) -> Result<egui::TextureId, String> {
        let [w, h] = resolution(size);
        if [w, h] == self.size && self.last.as_ref() == Some(&pose) {
            return Ok(self.id);
        }
        let [yaw, pitch] = pose.angles;
        let camera = Mat4::from_rotation_x(pitch)
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_translation(vec3(0., -325., 22.));
        let scale = (vec2(w as f32, h as f32) / half_extent(yaw, pitch)).min_element();
        // SAFETY: same current context as new(). The private FBO has a
        // matching depth attachment. Restore the screen before egui paints.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.target));
            if [w, h] != self.size {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.resolve));
                gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::SRGB8_ALPHA8 as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    None,
                );
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.texture),
                    0,
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                    return Err("Не удалось создать текстуру модели.".into());
                }
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.target));
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.color));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    self.samples,
                    glow::SRGB8_ALPHA8,
                    w,
                    h,
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::RENDERBUFFER,
                    Some(self.color),
                );
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.depth));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    self.samples,
                    glow::DEPTH_COMPONENT24,
                    w,
                    h,
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(self.depth),
                );
                gl.bind_renderbuffer(glow::RENDERBUFFER, None);
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                    return Err("Не удалось создать буфер изображения.".into());
                }
                self.size = [w, h];
            }
            gl.viewport(0, 0, w, h);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.enable(glow::MULTISAMPLE);
            gl.enable(glow::DEPTH_TEST);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(self.maps));
            gl.depth_mask(true);
            gl.clear_color(0., 0., 0., 0.);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.program));
            let loc = |name| gl.get_uniform_location(self.program, name);
            gl.uniform_matrix_4_f32_slice(loc("camera").as_ref(), false, &camera.to_cols_array());
            gl.uniform_2_f32(loc("scale").as_ref(), scale / w as f32, -scale / h as f32);
            gl.uniform_matrix_4_f32_slice(
                loc("joints[0]").as_ref(),
                false,
                pose.joints.as_flattened(),
            );
            gl.uniform_4_f32_slice(
                loc("highlights[0]").as_ref(),
                pose.highlights.as_flattened(),
            );
            gl.uniform_3_f32_slice(loc("shell").as_ref(), &pose.shell.map(|v| v as f32 / 255.));
            gl.uniform_3_f32_slice(
                loc("lightbar").as_ref(),
                &pose.light.map(|v| v as f32 / 255.),
            );
            gl.uniform_1_i32(loc("leds").as_ref(), pose.leds as i32);
            gl.uniform_2_f32_slice(
                loc("haptics").as_ref(),
                &pose.haptics.map(|v| v as f32 / 32.),
            );
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_elements(glow::TRIANGLES, self.opaque, glow::UNSIGNED_SHORT, 0);
            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.draw_elements(
                glow::TRIANGLES,
                self.count - self.opaque,
                glow::UNSIGNED_SHORT,
                self.opaque * 2,
            );
            gl.disable(glow::BLEND);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.resolve));
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        self.last = Some(pose);
        Ok(self.id)
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        // SAFETY: on_exit is called with the same current context. The
        // native texture itself belongs to egui after registration.
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vertices);
            gl.delete_buffer(self.indices);
            gl.delete_program(self.program);
            gl.delete_framebuffer(self.target);
            gl.delete_framebuffer(self.resolve);
            gl.delete_texture(self.maps);
            gl.delete_renderbuffer(self.color);
            gl.delete_renderbuffer(self.depth);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn render_target_is_bounded_even_on_large_displays() {
        assert_eq!(resolution(vec2(500., 300.)), [750, 450]);
        assert_eq!(resolution(vec2(3840., 2160.)), [1536, 864]);
        assert_eq!(resolution(vec2(0., 0.)), [1, 1]);
    }
}
