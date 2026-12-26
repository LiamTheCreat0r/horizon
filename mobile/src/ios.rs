//! The launcher for the iOS app (ios/Host.swift): a C interface that draws into the app's Metal
//! layer. The app owns UIKit, because the game's own window library takes the app over when the
//! game starts and there can only be one.

use crate::files::Folders;
use crate::launcher::{no_game, Launcher};
use crate::{i18n, ui, Platform};
use egui::{Event, Margin, Pos2, RawInput, Rect, TouchDeviceId, TouchId, TouchPhase};
use egui_wgpu::{wgpu, Renderer, RendererOptions, ScreenDescriptor};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;

type OpenUrl = extern "C" fn(*const c_char);
/// False when the app has no game in it.
type StartGame = extern "C" fn(c_int, *const *const c_char) -> bool;

struct Ios {
    open_url: OpenUrl,
    start_game: StartGame,
}

impl Platform for Ios {
    fn open_url(&self, url: &str) -> Result<(), String> {
        let url = CString::new(url).map_err(|e| e.to_string())?;
        (self.open_url)(url.as_ptr());
        Ok(())
    }

    fn start_game(&self, args: &[String]) -> Result<(), String> {
        let args: Vec<CString> = args
            .iter()
            .map(|arg| CString::new(arg.as_str()))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let pointers: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
        if (self.start_game)(pointers.len() as c_int, pointers.as_ptr()) {
            Ok(())
        } else {
            Err(no_game())
        }
    }
}

pub struct App {
    launcher: Launcher,
    ctx: egui::Context,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    events: Vec<Event>,
    /// A frame is due: the player touched the screen, or the launcher's work moved on.
    due: Arc<AtomicBool>,
    drawn: Option<Screen>,
    started: Instant,
}

/// The app's screen: its size and what the system covers, in points.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Screen {
    width: f32,
    height: f32,
    scale: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    dark: bool,
}

/// # Safety
/// `text` is a valid NUL-terminated string.
unsafe fn string(text: *const c_char) -> String {
    CStr::from_ptr(text).to_string_lossy().into_owned()
}

/// Makes the launcher, drawing into `layer`; null when the device has no usable Metal.
///
/// # Safety
/// `layer` is a CAMetalLayer that outlives the launcher, and the strings are valid and
/// NUL-terminated. Every function here is called on the main thread; `open_url` and `start_game`
/// are called from any.
#[no_mangle]
pub unsafe extern "C" fn horizon_mobile_new(
    layer: *mut c_void,
    data: *const c_char,
    shared: *const c_char,
    locale: *const c_char,
    open_url: OpenUrl,
    start_game: StartGame,
) -> *mut App {
    i18n::set_locale(&string(locale));
    let folders = Folders {
        data: PathBuf::from(string(data)),
        shared: PathBuf::from(string(shared)),
    };
    let platform = Ios {
        open_url,
        start_game,
    };
    match pollster::block_on(App::new(layer, folders, platform)) {
        Ok(app) => Box::into_raw(Box::new(app)),
        Err(e) => {
            eprintln!("Horizon: the launcher can't draw: {e}");
            std::ptr::null_mut()
        }
    }
}

/// Draws a frame if one is due. Call it at each display refresh.
///
/// # Safety
/// `app` comes from [`horizon_mobile_new`] and was not freed.
#[no_mangle]
pub unsafe extern "C" fn horizon_mobile_frame(app: *mut App, screen: Screen) {
    (*app).frame(screen);
}

/// A finger at `x`, `y` (points): `phase` 0 down, 1 moved, 2 up, 3 cancelled.
///
/// # Safety
/// As [`horizon_mobile_frame`].
#[no_mangle]
pub unsafe extern "C" fn horizon_mobile_touch(app: *mut App, phase: c_int, x: f32, y: f32) {
    (*app).touch(phase, Pos2::new(x, y));
}

/// # Safety
/// As [`horizon_mobile_frame`]; `app` is not used again.
#[no_mangle]
pub unsafe extern "C" fn horizon_mobile_free(app: *mut App) {
    drop(Box::from_raw(app));
}

impl App {
    async fn new(layer: *mut c_void, folders: Folders, platform: Ios) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        // SAFETY: the caller of `horizon_mobile_new` keeps the layer alive.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer))
        }
        .map_err(|e| e.to_string())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("no surface format")?;
        // egui blends in gamma space.
        config.format = config.format.remove_srgb_suffix();
        let renderer = Renderer::new(&device, config.format, RendererOptions::default());
        let ctx = egui::Context::default();
        ui::setup(&ctx);
        let due = Arc::new(AtomicBool::new(true));
        let ask = due.clone();
        ctx.set_request_repaint_callback(move |_| ask.store(true, Relaxed));
        let repaint = ctx.clone();
        let launcher = Launcher::new(
            folders,
            Box::new(platform),
            Box::new(move || repaint.request_repaint()),
        );
        Ok(Self {
            launcher,
            ctx,
            surface,
            config,
            device,
            queue,
            renderer,
            events: Vec::new(),
            due,
            drawn: None,
            started: Instant::now(),
        })
    }

    fn touch(&mut self, phase: c_int, pos: Pos2) {
        let phase = match phase {
            0 => TouchPhase::Start,
            1 => TouchPhase::Move,
            2 => TouchPhase::End,
            _ => TouchPhase::Cancel,
        };
        self.events.push(Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(0),
            phase,
            pos,
            force: None,
        });
        // egui's buttons listen to a pointer, which one finger is.
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match phase {
            TouchPhase::Start => self.events.extend([Event::PointerMoved(pos), button(true)]),
            TouchPhase::Move => self.events.push(Event::PointerMoved(pos)),
            TouchPhase::End => self.events.extend([button(false), Event::PointerGone]),
            TouchPhase::Cancel => self.events.push(Event::PointerGone),
        }
        self.due.store(true, Relaxed);
    }

    fn frame(&mut self, screen: Screen) {
        let changed = self.drawn != Some(screen);
        if !self.due.swap(false, Relaxed) && !changed {
            return;
        }
        let size = [
            (screen.width * screen.scale).round() as u32,
            (screen.height * screen.scale).round() as u32,
        ];
        if size.contains(&0) {
            return;
        }
        if changed {
            [self.config.width, self.config.height] = size;
            self.surface.configure(&self.device, &self.config);
            self.drawn = Some(screen);
        }
        self.ctx.set_pixels_per_point(screen.scale);
        self.ctx.set_theme(if screen.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(screen.width, screen.height),
            )),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        let points = |v: f32| v.clamp(0.0, 127.0).ceil() as i8;
        let insets = Margin {
            left: points(screen.left),
            top: points(screen.top),
            right: points(screen.right),
            bottom: points(screen.bottom),
        };
        let output = self
            .ctx
            .run_ui(input, |ui| ui::show(ui, &self.launcher, insets));
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                self.renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }
        self.draw(
            &self.ctx.tessellate(output.shapes, screen.scale),
            &ScreenDescriptor {
                size_in_pixels: size,
                pixels_per_point: screen.scale,
            },
        );
        for id in &output.textures_delta.free {
            self.renderer.free_texture(id);
        }
    }

    fn draw(&mut self, jobs: &[egui::ClippedPrimitive], screen: &ScreenDescriptor) {
        use wgpu::CurrentSurfaceTexture as Texture;
        let texture = match self.surface.get_current_texture() {
            Texture::Success(texture) | Texture::Suboptimal(texture) => texture,
            // Try again at the next refresh, with the layer set up anew.
            _ => {
                self.drawn = None;
                return;
            }
        };
        let view = texture.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut commands =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, jobs, screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), jobs, screen);
        }
        commands.push(encoder.finish());
        self.queue.submit(commands);
        self.queue.present(texture);
    }
}
