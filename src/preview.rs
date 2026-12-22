use super::*;
use eframe::{
    egui_glow::CallbackFn,
    glow::{self, HasContext},
};
use std::sync::Weak;

// Each input frame is uploaded once. Moving the crop only changes uniforms.
pub struct Preview {
    program: glow::Program,
    vao: glow::VertexArray,
    planes: [glow::Texture; 2],
    size: (usize, usize),
    last: Weak<Vec<u8>>,
}
impl Preview {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            for (kind, src) in [
                (
                    glow::VERTEX_SHADER,
                    r#"#version 140
 out vec2 uv;
 uniform vec3 crop;
 void main(){
 vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);
 gl_Position=vec4(p*2.-1.,0.,1.);
 uv=crop.xy+(vec2(p.x,1.-p.y)-0.5)*crop.z;
 }"#,
                ),
                (
                    glow::FRAGMENT_SHADER,
                    r#"#version 140
 uniform sampler2D luma;
 uniform sampler2D chroma;
 in vec2 uv;
 out vec4 color;
 void main(){
 float y=(texture(luma,uv).r-16./255.)*1.16438;
 vec2 c=texture(chroma,uv).rg-128./255.;
 color=vec4(y+1.59603*c.y,y-.39176*c.x-.81297*c.y,y+2.01723*c.x,1.);
 }"#,
                ),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, src);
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
            let vao = gl.create_vertex_array()?;
            let planes = [gl.create_texture()?, gl.create_texture()?];
            gl.use_program(Some(program));
            for (i, &tex) in planes.iter().enumerate() {
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                // Mipmaps keep a native-size source clean in a small preview.
                for (param, filter) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, param, filter as i32);
                }
                for param in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, param, glow::CLAMP_TO_EDGE as i32);
                }
                gl.uniform_1_i32(
                    gl.get_uniform_location(program, ["luma", "chroma"][i])
                        .as_ref(),
                    i as i32,
                );
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            Ok(Self {
                program,
                vao,
                planes,
                size: (0, 0),
                last: Weak::new(),
            })
        }
    }
    pub fn draw(
        this: Arc<Mutex<Self>>,
        rect: egui::Rect,
        pic: video::Pic,
        center: Point,
        zoom: f32,
    ) -> egui::PaintCallback {
        egui::PaintCallback {
            rect,
            callback: Arc::new(CallbackFn::new(move |_, p| {
                let gl = p.gl();
                let mut preview = this.lock().unwrap();
                let fresh = !Weak::ptr_eq(&preview.last, &Arc::downgrade(&pic.data));
                let (w, h) = (pic.w, pic.h);
                let resized = preview.size != (w, h);
                let (y, uv) = pic.data.split_at(w * h);
                unsafe {
                    gl.use_program(Some(preview.program));
                    gl.bind_vertex_array(Some(preview.vao));
                    for (i, &tex) in preview.planes.iter().enumerate() {
                        gl.active_texture(glow::TEXTURE0 + i as u32);
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                        let (w, h) = ((w >> i) as i32, (h >> i) as i32);
                        let format = [glow::RED, glow::RG][i];
                        let pixels = glow::PixelUnpackData::Slice(Some([y, uv][i]));
                        if resized {
                            gl.tex_image_2d(
                                glow::TEXTURE_2D,
                                0,
                                [glow::R8, glow::RG8][i] as i32,
                                w,
                                h,
                                0,
                                format,
                                glow::UNSIGNED_BYTE,
                                pixels,
                            );
                        } else if fresh {
                            gl.tex_sub_image_2d(
                                glow::TEXTURE_2D,
                                0,
                                0,
                                0,
                                w,
                                h,
                                format,
                                glow::UNSIGNED_BYTE,
                                pixels,
                            );
                        }
                        if resized || fresh {
                            gl.generate_mipmap(glow::TEXTURE_2D);
                        }
                    }
                    gl.uniform_3_f32(
                        gl.get_uniform_location(preview.program, "crop").as_ref(),
                        center.0,
                        center.1,
                        zoom.recip(),
                    );
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, None);
                    gl.bind_vertex_array(None);
                    gl.use_program(None);
                }
                preview.size = (w, h);
                preview.last = Arc::downgrade(&pic.data);
            })),
        }
    }
    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
            for &t in &self.planes {
                gl.delete_texture(t);
            }
        }
    }
}
