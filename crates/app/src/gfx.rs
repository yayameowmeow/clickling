// SPDX-License-Identifier: GPL-3.0-or-later
//! A tiny OpenGL renderer for textured, tinted, optionally masked triangles,
//! run inside egui paint callbacks. All colors are premultiplied, gamma space
//! (like a browser compositor), blended with ONE, ONE_MINUS_SRC_ALPHA.

use glow::HasContext;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TexId(pub u32);

/// The built-in 1×1 opaque white texture.
pub const WHITE: TexId = TexId(0);

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub muv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// texture × color
    Image = 0,
    /// texture alpha × color (silhouettes, shadows)
    Silhouette = 1,
}

#[derive(Clone, Debug)]
pub struct Cmd {
    pub tex: TexId,
    pub mask: TexId,
    pub mode: Mode,
    pub start: u32,
    pub count: u32,
}

/// A list of triangles in window pixels, built on the CPU each frame.
#[derive(Default, Clone)]
pub struct DrawList {
    pub verts: Vec<Vertex>,
    pub cmds: Vec<Cmd>,
}

/// A 2D affine transform `[a c e; b d f]` mapping (x,y) → (a x + c y + e, b x + d y + f).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f32; 6]);

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn translate(x: f32, y: f32) -> Affine {
        Affine([1.0, 0.0, 0.0, 1.0, x, y])
    }
    pub fn scale(sx: f32, sy: f32) -> Affine {
        Affine([sx, 0.0, 0.0, sy, 0.0, 0.0])
    }
    pub fn rotate(rad: f32) -> Affine {
        let (s, c) = rad.sin_cos();
        Affine([c, s, -s, c, 0.0, 0.0])
    }
    /// self ∘ o  (apply `o` first, then `self`), like CSS `transform: self o`.
    pub fn then_apply(&self, o: &Affine) -> Affine {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = o.0;
        Affine([a * a2 + c * b2, b * a2 + d * b2, a * c2 + c * d2, b * c2 + d * d2, a * e2 + c * f2 + e, b * e2 + d * f2 + f])
    }
    /// CSS-style: transform about an origin point.
    pub fn about(origin: [f32; 2], t: &Affine) -> Affine {
        Affine::translate(origin[0], origin[1]).then_apply(t).then_apply(&Affine::translate(-origin[0], -origin[1]))
    }
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * p[0] + c * p[1] + e, b * p[0] + d * p[1] + f]
    }
    pub fn invert(&self) -> Affine {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-12 {
            return Affine::IDENTITY;
        }
        let i = 1.0 / det;
        Affine([d * i, -b * i, -c * i, a * i, (c * f - d * e) * i, (b * e - a * f) * i])
    }
}

pub fn premul(c: [f32; 3], a: f32) -> [f32; 4] {
    [c[0] * a, c[1] * a, c[2] * a, a]
}

impl DrawList {

    fn push_cmd(&mut self, tex: TexId, mask: TexId, mode: Mode, n: u32) {
        let start = self.verts.len() as u32 - n;
        if let Some(last) = self.cmds.last_mut() {
            if last.tex == tex && last.mask == mask && last.mode == mode && last.start + last.count == start {
                last.count += n;
                return;
            }
        }
        self.cmds.push(Cmd { tex, mask, mode, start, count: n });
    }

    /// Draw a texture into the local rect `r = [x, y, w, h]`, transformed by `xf`.
    /// `uv` is the source sub-rect in 0..1. `mask` (with its own transform from
    /// window pixels to mask uv) optionally multiplies the result by its alpha.
    #[allow(clippy::too_many_arguments)]
    pub fn quad(&mut self, tex: TexId, mode: Mode, r: [f32; 4], uv: [f32; 4], xf: &Affine, color: [f32; 4], mask: Option<(TexId, &Affine)>) {
        let [x, y, w, h] = r;
        let pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let uvs = [[uv[0], uv[1]], [uv[2], uv[1]], [uv[2], uv[3]], [uv[0], uv[3]]];
        let mut v = [Vertex::default(); 4];
        for i in 0..4 {
            let p = xf.apply(pts[i]);
            let muv = mask.map(|(_, m)| m.apply(p)).unwrap_or([0.5, 0.5]);
            v[i] = Vertex { pos: p, uv: uvs[i], muv, color };
        }
        for i in [0, 1, 2, 0, 2, 3] {
            self.verts.push(v[i]);
        }
        self.push_cmd(tex, mask.map(|m| m.0).unwrap_or(WHITE), mode, 6);
    }

    /// Raw triangles (positions already in window pixels).
    pub fn triangles(&mut self, tex: TexId, mode: Mode, verts: &[Vertex], mask: TexId) {
        if verts.is_empty() {
            return;
        }
        self.verts.extend_from_slice(verts);
        self.push_cmd(tex, mask, mode, verts.len() as u32);
    }

}

/// Premultiplied RGBA8 pixels.
#[derive(Clone)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

enum Pending {
    Upload(TexId, Arc<Pixels>, bool),
    Free(TexId),
}

/// Texture registry shared between the UI thread (which allocates ids and
/// queues uploads) and the GL callback (which performs them).
#[derive(Clone)]
pub struct Textures {
    next: Arc<AtomicU32>,
    pending: Arc<Mutex<Vec<Pending>>>,
}

impl Default for Textures {
    fn default() -> Self {
        Textures { next: Arc::new(AtomicU32::new(1)), pending: Arc::new(Mutex::new(Vec::new())) }
    }
}

impl Textures {
    /// Queue an upload; returns the id to draw with right away.
    pub fn add(&self, px: Pixels, smooth: bool) -> TexId {
        let id = TexId(self.next.fetch_add(1, Ordering::Relaxed));
        self.pending.lock().unwrap().push(Pending::Upload(id, Arc::new(px), smooth));
        id
    }
    pub fn free(&self, id: TexId) {
        if id != WHITE {
            self.pending.lock().unwrap().push(Pending::Free(id));
        }
    }
}

/// GL-side state; lives inside the paint callback.
pub struct Renderer {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    u_screen: Option<glow::UniformLocation>,
    u_mode: Option<glow::UniformLocation>,
    u_tex: Option<glow::UniformLocation>,
    u_mask: Option<glow::UniformLocation>,
    tex: HashMap<TexId, glow::Texture>,
    src: Textures,
}

impl Renderer {
    /// # Safety
    /// Must be called with the GL context current.
    pub unsafe fn new(gl: &glow::Context, src: Textures) -> Result<Renderer, String> {
        let ver = egui_glow::ShaderVersion::get(gl);
        let (vin, vout, fin, fout, texf) = if ver.is_new_shader_interface() {
            ("in", "out", "in", "out vec4 o_color;", "texture")
        } else {
            ("attribute", "varying", "varying", "", "texture2D")
        };
        let frag_out = if ver.is_new_shader_interface() { "o_color" } else { "gl_FragColor" };
        let prec = if ver.is_embedded() { "precision mediump float;" } else { "" };
        let vs = format!(
            "{}\n{prec}\nuniform vec2 u_screen;\n{vin} vec2 a_pos;\n{vin} vec2 a_uv;\n{vin} vec2 a_muv;\n{vin} vec4 a_color;\n\
             {vout} vec2 v_uv;\n{vout} vec2 v_muv;\n{vout} vec4 v_color;\n\
             void main() {{ v_uv = a_uv; v_muv = a_muv; v_color = a_color;\n\
             gl_Position = vec4(a_pos.x / u_screen.x * 2.0 - 1.0, 1.0 - a_pos.y / u_screen.y * 2.0, 0.0, 1.0); }}\n",
            ver.version_declaration()
        );
        let fs = format!(
            "{}\n{prec}\nuniform sampler2D u_tex;\nuniform sampler2D u_mask;\nuniform int u_mode;\n\
             {fin} vec2 v_uv;\n{fin} vec2 v_muv;\n{fin} vec4 v_color;\n{fout}\n\
             void main() {{ vec4 t = {texf}(u_tex, v_uv); float m = {texf}(u_mask, v_muv).a;\n\
               if (any(lessThan(v_muv, vec2(0.0))) || any(greaterThan(v_muv, vec2(1.0)))) m = 0.0;\n\
             if (u_mode == 1) t = vec4(t.a);\n {frag_out} = t * v_color * m; }}\n",
            ver.version_declaration()
        );
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src) in [(glow::VERTEX_SHADER, &vs), (glow::FRAGMENT_SHADER, &fs)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(format!("shader: {}", gl.get_shader_info_log(s)));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            for (i, n) in ["a_pos", "a_uv", "a_muv", "a_color"].iter().enumerate() {
                gl.bind_attrib_location(program, i as u32, n);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(format!("link: {}", gl.get_program_info_log(program)));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let stride = std::mem::size_of::<Vertex>() as i32;
            for (i, (n, off)) in [(2, 0), (2, 8), (2, 16), (4, 24)].iter().enumerate() {
                gl.enable_vertex_attrib_array(i as u32);
                gl.vertex_attrib_pointer_f32(i as u32, *n, glow::FLOAT, false, stride, *off);
            }
            gl.bind_vertex_array(None);
            let mut r = Renderer {
                u_screen: gl.get_uniform_location(program, "u_screen"),
                u_mode: gl.get_uniform_location(program, "u_mode"),
                u_tex: gl.get_uniform_location(program, "u_tex"),
                u_mask: gl.get_uniform_location(program, "u_mask"),
                program,
                vao,
                vbo,
                tex: HashMap::new(),
                src,
            };
            r.upload(gl, WHITE, &Pixels { w: 1, h: 1, data: vec![255; 4] }, false);
            Ok(r)
        }
    }

    unsafe fn upload(&mut self, gl: &glow::Context, id: TexId, px: &Pixels, smooth: bool) {
        unsafe {
            let t = match self.tex.get(&id) {
                Some(t) => *t,
                None => {
                    let t = gl.create_texture().expect("texture");
                    self.tex.insert(id, t);
                    t
                }
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                px.w as i32,
                px.h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&px.data)),
            );
            let min = if smooth { glow::LINEAR_MIPMAP_LINEAR } else { glow::LINEAR };
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            if smooth {
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
        }
    }

    /// # Safety
    /// Must be called with the GL context current (inside a paint callback).
    pub unsafe fn paint(&mut self, gl: &glow::Context, screen_px: [u32; 2], list: &DrawList) {
        unsafe {
            let pending: Vec<Pending> = std::mem::take(&mut *self.src.pending.lock().unwrap());
            for p in pending {
                match p {
                    Pending::Upload(id, px, smooth) => self.upload(gl, id, &px, smooth),
                    Pending::Free(id) => {
                        if let Some(t) = self.tex.remove(&id) {
                            gl.delete_texture(t);
                        }
                    }
                }
            }
            if list.cmds.is_empty() {
                return;
            }
            gl.viewport(0, 0, screen_px[0] as i32, screen_px[1] as i32);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ONE_MINUS_DST_ALPHA, glow::ONE);
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(self.u_screen.as_ref(), screen_px[0] as f32, screen_px[1] as f32);
            gl.uniform_1_i32(self.u_tex.as_ref(), 0);
            gl.uniform_1_i32(self.u_mask.as_ref(), 1);
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            let bytes = std::slice::from_raw_parts(list.verts.as_ptr() as *const u8, std::mem::size_of_val(list.verts.as_slice()));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            let white = self.tex[&WHITE];
            for c in &list.cmds {
                let t = self.tex.get(&c.tex).copied().unwrap_or(white);
                let m = self.tex.get(&c.mask).copied().unwrap_or(white);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(m));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.uniform_1_i32(self.u_mode.as_ref(), c.mode as i32);
                gl.draw_arrays(glow::TRIANGLES, c.start as i32, c.count as i32);
            }
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }
}

/// Shared slot for the renderer, created lazily inside the first callback.
pub type SharedRenderer = Arc<Mutex<Option<Renderer>>>;

/// Make an egui shape that paints `list` with the shared renderer.
pub fn callback(rect: egui::Rect, shared: SharedRenderer, textures: Textures, list: Arc<DrawList>) -> egui::Shape {
    let cb = egui_glow::CallbackFn::new(move |info, painter| {
        let gl = painter.gl();
        let mut g = shared.lock().unwrap();
        if g.is_none() {
            match unsafe { Renderer::new(gl, textures.clone()) } {
                Ok(r) => *g = Some(r),
                Err(e) => {
                    log::error!("renderer init failed: {e}");
                    return;
                }
            }
        }
        unsafe { g.as_mut().unwrap().paint(gl, info.screen_size_px, &list) };
    });
    egui::Shape::Callback(egui::PaintCallback { rect, callback: Arc::new(cb) })
}
