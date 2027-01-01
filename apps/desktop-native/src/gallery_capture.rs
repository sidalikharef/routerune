// SPDX-License-Identifier: Apache-2.0
//! Explicit developer-only offline gallery capture. This module is not in any
//! production binary or ordinary test run. It renders the existing app content
//! using eframe's real egui_glow painter and a local Mesa EGL pbuffer.
use super::{helper_ui, App, ConnectWorkspace, Tab};
use eframe::{
    egui,
    egui_glow::Painter,
    glow::{self, HasContext},
};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    fs::OpenOptions,
    io::Write,
    path::Path,
    ptr,
    sync::Arc,
};

type EglHandle = *mut c_void;
type EglInt = i32;
type EglBool = u32;
type EglGetProcAddress = unsafe extern "C" fn(*const c_char) -> *const c_void;
type EglMakeCurrent = unsafe extern "C" fn(EglHandle, EglHandle, EglHandle, EglHandle) -> EglBool;
type EglDestroy = unsafe extern "C" fn(EglHandle, EglHandle) -> EglBool;
type EglTerminate = unsafe extern "C" fn(EglHandle) -> EglBool;

struct Offscreen {
    library: EglHandle,
    display: EglHandle,
    surface: EglHandle,
    context: EglHandle,
    get_proc: EglGetProcAddress,
    make_current: EglMakeCurrent,
    destroy_surface: EglDestroy,
    destroy_context: EglDestroy,
    terminate: EglTerminate,
}

impl Offscreen {
    fn new(width: i32, height: i32) -> Self {
        // EGL is loaded only when this ignored developer test is invoked.
        // No new build dependency, graphics/window server or network service.
        unsafe {
            let library = libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            assert!(!library.is_null(), "Mesa EGL runtime unavailable");
            macro_rules! symbol {
                ($name:literal, $signature:ty) => {{
                    let name = CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()).unwrap();
                    let address = libc::dlsym(library, name.as_ptr());
                    assert!(!address.is_null(), "Missing EGL symbol {}", $name);
                    std::mem::transmute::<*mut c_void, $signature>(address)
                }};
            }
            let get_platform_display = symbol!(
                "eglGetPlatformDisplay",
                unsafe extern "C" fn(u32, EglHandle, *const isize) -> EglHandle
            );
            let initialize = symbol!(
                "eglInitialize",
                unsafe extern "C" fn(EglHandle, *mut EglInt, *mut EglInt) -> EglBool
            );
            let bind_api = symbol!("eglBindAPI", unsafe extern "C" fn(u32) -> EglBool);
            let choose = symbol!(
                "eglChooseConfig",
                unsafe extern "C" fn(
                    EglHandle,
                    *const EglInt,
                    *mut EglHandle,
                    EglInt,
                    *mut EglInt,
                ) -> EglBool
            );
            let create_surface = symbol!(
                "eglCreatePbufferSurface",
                unsafe extern "C" fn(EglHandle, EglHandle, *const EglInt) -> EglHandle
            );
            let create_context = symbol!(
                "eglCreateContext",
                unsafe extern "C" fn(EglHandle, EglHandle, EglHandle, *const EglInt) -> EglHandle
            );
            let get_proc = symbol!("eglGetProcAddress", EglGetProcAddress);
            let make_current = symbol!("eglMakeCurrent", EglMakeCurrent);
            let destroy_surface = symbol!("eglDestroySurface", EglDestroy);
            let destroy_context = symbol!("eglDestroyContext", EglDestroy);
            let terminate = symbol!("eglTerminate", EglTerminate);
            const NONE: EglInt = 0x3038;
            let display = get_platform_display(0x31dd, ptr::null_mut(), ptr::null());
            assert!(!display.is_null(), "Surfaceless EGL display unavailable");
            assert_ne!(
                initialize(display, ptr::null_mut(), ptr::null_mut()),
                0,
                "Surfaceless EGL initialization failed"
            );
            assert_ne!(bind_api(0x30a2), 0, "Desktop OpenGL unavailable");
            let attributes = [
                0x3033, 1, // SURFACE_TYPE, PBUFFER_BIT
                0x3040, 8, // RENDERABLE_TYPE, OPENGL_BIT
                0x3024, 8, // RED_SIZE
                0x3023, 8, // GREEN_SIZE
                0x3022, 8, // BLUE_SIZE
                0x3021, 8, // ALPHA_SIZE
                NONE,
            ];
            let mut config = ptr::null_mut();
            let mut count = 0;
            assert_ne!(
                choose(display, attributes.as_ptr(), &mut config, 1, &mut count),
                0
            );
            assert_eq!(count, 1, "No RGBA EGL config");
            let surface = create_surface(
                display,
                config,
                [0x3057, width, 0x3056, height, NONE].as_ptr(),
            );
            assert!(!surface.is_null(), "Pbuffer unavailable");
            let context = create_context(display, config, ptr::null_mut(), [NONE].as_ptr());
            assert!(!context.is_null(), "OpenGL context unavailable");
            assert_ne!(make_current(display, surface, surface, context), 0);
            Self {
                library,
                display,
                surface,
                context,
                get_proc,
                make_current,
                destroy_surface,
                destroy_context,
                terminate,
            }
        }
    }
    fn gl(&self) -> Arc<glow::Context> {
        // EGL thread-local context remains current for the painter lifetime.
        Arc::new(unsafe {
            glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap();
                (self.get_proc)(name.as_ptr())
            })
        })
    }
}

impl Drop for Offscreen {
    fn drop(&mut self) {
        unsafe {
            (self.make_current)(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            (self.destroy_context)(self.display, self.context);
            (self.destroy_surface)(self.display, self.surface);
            (self.terminate)(self.display);
            libc::dlclose(self.library);
        }
    }
}

fn capture(output: &Path, name: &str, logical: [u32; 2], configure: impl FnOnce(&mut App)) {
    let pixels = [logical[0] * 2, logical[1] * 2];
    let offscreen = Offscreen::new(pixels[0] as i32, pixels[1] as i32);
    let gl = offscreen.gl();
    let mut painter = Painter::new(gl.clone(), "", None, false).expect("egui_glow painter");
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx);
    // Never retain machine-supplied optional endpoint/path data, even in this
    // test-only screenshot harness. App::update/tick/tray are never called.
    app.release_origin = None;
    app.helper_ui = helper_ui::HelperUi::new(None);
    configure(&mut app);
    for frame in 0..8 {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(logical[0] as f32, logical[1] as f32),
            )),
            time: Some(frame as f64 / 60.0),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.0);
        let rendered = ctx.run(input, |ctx| app.render_main(ctx));
        assert_eq!(rendered.pixels_per_point, 2.0);
        let meshes = ctx.tessellate(rendered.shapes, rendered.pixels_per_point);
        painter.clear(pixels, [0.0, 0.0, 0.0, 1.0]);
        painter.paint_and_update_textures(
            pixels,
            rendered.pixels_per_point,
            &meshes,
            &rendered.textures_delta,
        );
    }
    assert!(!app.preview_busy() && app.pending_release.is_none());
    let stride = pixels[0] as usize * 4;
    let mut rgba = vec![0u8; stride * pixels[1] as usize];
    unsafe {
        gl.finish();
        gl.read_pixels(
            0,
            0,
            pixels[0] as i32,
            pixels[1] as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut rgba)),
        );
        assert_eq!(gl.get_error(), glow::NO_ERROR, "Gallery GL readback failed");
    }
    // OpenGL reads bottom-up. Flip whole rows (no retouching or overlays).
    for row in 0..pixels[1] as usize / 2 {
        let offset = row * stride;
        let opposite = (pixels[1] as usize - 1 - row) * stride;
        let (before, after) = rgba.split_at_mut(opposite);
        before[offset..offset + stride].swap_with_slice(&mut after[..stride]);
    }
    assert!(rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] > 180 && p[1] > 180));
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    let pixmap = resvg::tiny_skia::Pixmap::from_vec(
        rgba,
        resvg::tiny_skia::IntSize::from_wh(pixels[0], pixels[1]).unwrap(),
    )
    .unwrap();
    let encoded = pixmap.encode_png().unwrap();
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output.join(name))
        .expect("gallery output must be new");
    file.write_all(&encoded).unwrap();
    painter.destroy();
}

#[test]
#[ignore = "explicit offline developer gallery capture; requires Mesa EGL and new output directory"]
fn capture_native_fixture_gallery() {
    let output = std::env::var_os("ROUTERUNE_GALLERY_OUT").expect("specify output directory");
    let output = Path::new(&output);
    assert!(output.is_dir() && output.read_dir().unwrap().next().is_none());
    capture(output, "connection.png", [540, 720], |app| {
        app.tunnel_ui.fixture_gallery_ready();
    });
    capture(output, "recovery.png", [540, 720], |app| {
        app.tunnel_ui.fixture_uncertain_session();
    });
    capture(output, "ready.png", [540, 720], |app| {
        app.tunnel_ui.fixture_gallery_authorized();
    });
    capture(output, "busy.png", [540, 720], |app| {
        app.tunnel_ui.fixture_gallery_busy();
    });
    capture(output, "comparison.png", [540, 720], |app| {
        app.workspace = ConnectWorkspace::Compare;
        // The fixture deliberately flags an interrupted round rather than
        // depicting an unearned comparison recommendation.
        app.ping_ui.fixture_gallery_comparison();
    });
    capture(output, "relay-plan.png", [540, 720], |app| {
        app.workspace = ConnectWorkspace::RelayPlan;
    });
    capture(output, "contact.png", [390, 560], |app| {
        app.tab = Tab::Contact;
    });
}
