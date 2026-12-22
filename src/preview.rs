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
 uniform vec4 crop;
 void main(){
 vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);
 gl_Position=vec4(p*2.-1.,0.,1.);
 uv=crop.xy+(vec2(p.x,1.-p.y)-0.5)*crop.zw;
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
        clip: egui::Rect,
        pic: video::Pic,
        center: Point,
        zoom: f32,
    ) -> egui::PaintCallback {
        let (rect, center, size) = visible(rect, clip, center, zoom);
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
                    gl.uniform_4_f32(
                        gl.get_uniform_location(preview.program, "crop").as_ref(),
                        center.0,
                        center.1,
                        size.0,
                        size.1,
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
/// The part of the preview that is on the screen, and the part of the picture that belongs there.
/// OpenGL gets only this part: a rectangle that starts above the window would be squeezed into it.
fn visible(rect: egui::Rect, clip: egui::Rect, center: Point, zoom: f32) -> (egui::Rect, Point, Point) {
    let part = rect.intersect(clip);
    if !part.is_positive() {
        return (rect, center, (zoom.recip(), zoom.recip()));
    }
    let size = (part.width() / rect.width(), part.height() / rect.height());
    let off = (part.center() - rect.center()) / rect.size();
    (
        part,
        (center.0 + off.x / zoom, center.1 + off.y / zoom),
        (size.0 / zoom, size.1 / zoom),
    )
}
#[test]
fn scrolled_preview_keeps_its_shape() {
    let clip = egui::Rect::from_min_max(egui::pos2(0., 100.), egui::pos2(1000., 900.));
    let rect = |top: f32| egui::Rect::from_min_size(egui::pos2(20., top), egui::vec2(800., 450.));
    let (r, c, s) = visible(rect(120.), clip, (0.4, 0.6), 2.);
    assert_eq!((r, c, s), (rect(120.), (0.4, 0.6), (0.5, 0.5)));
    // Scrolled by 220: the upper 200 points are hidden.
    let (r, c, s) = visible(rect(-100.), clip, (0.5, 0.5), 1.);
    assert_eq!((r.top(), r.bottom()), (100., 350.));
    // Points per picture height stay the same, and the lower border shows the lower border.
    assert!((r.height() / s.1 - 450.).abs() < 0.01);
    assert!((c.1 + s.1 / 2. - 1.).abs() < 0.001 && s.0 == 1.);
}
/// Draws with the real graphics driver and reads the pixels of the window back.
#[test]
#[ignore = "Opens a small window for a moment"]
fn draws_scrolled_picture() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    struct Probe {
        gpu: Arc<Mutex<Preview>>,
        pic: video::Pic,
        top: f32,
        seen: Arc<Mutex<Vec<(f32, u8)>>>,
        asked: bool,
    }
    impl eframe::App for Probe {
        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let rect = egui::Rect::from_min_size(egui::pos2(20., self.top), egui::vec2(320., 180.));
                let clip = ui.clip_rect().intersect(ctx.screen_rect());
                let (gpu, pic) = (self.gpu.clone(), self.pic.clone());
                ui.painter().add(Preview::draw(gpu, rect, clip, pic, (0.5, 0.5), 1.));
            });
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = shot {
                let k = ctx.pixels_per_point();
                *self.seen.lock().unwrap() = (0..18)
                    .map(|i| i as f32 * 10. + 5.)
                    .filter(|y| self.top + y > 1.)
                    .map(|y| {
                        let at = ((180. * k) as usize, ((self.top + y) * k) as usize);
                        (y / 180., image[at].r())
                    })
                    .collect();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !self.asked {
                self.asked = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint();
        }
    }
    // Black at the top, white at the bottom.
    let (w, h) = (320, 180);
    let mut data = vec![128u8; w * h * 3 / 2];
    for y in 0..h {
        data[y * w..][..w].fill(16 + (y * 219 / h) as u8);
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let out = seen.clone();
    eframe::run_native(
        "Kadraj test",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([360., 240.])
                .with_active(false),
            event_loop_builder: Some(Box::new(|b| {
                b.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |cc| {
            Ok(Box::new(Probe {
                gpu: Arc::new(Mutex::new(Preview::new(cc.gl.as_ref().unwrap())?)),
                pic: video::Pic::new(w, h, data),
                top: std::env::var("KADRAJ_UST").map_or(-100., |v| v.parse().unwrap()),
                seen: out,
                asked: false,
            }))
        }),
    )
    .unwrap();
    let seen = seen.lock().unwrap();
    eprintln!("{seen:?}");
    assert!(seen.len() >= 8);
    for &(part, v) in seen.iter() {
        assert!((v as f32 / 255. - part).abs() < 0.03, "{part}: {v}");
    }
}
