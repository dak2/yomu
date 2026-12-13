use super::*;
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_io_surface::{
    kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth,
    IOSurfaceLockOptions, IOSurfaceRef,
};
use objc2_quartz_core::{CALayer, CATransaction};
use std::sync::Arc;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

pub fn run(path: PathBuf, start: Instant) -> Result<(), Box<dyn std::error::Error>> {
    let events = EventLoop::<Instant>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let ctx = Context::default();
    ctx.set_request_repaint_callback(move |event| {
        if let Some(deadline) = Instant::now().checked_add(event.delay) {
            let _ = proxy.send_event(deadline);
        }
    });
    let app = desktop_app(&ctx, path, start);
    let mut desktop = Desktop {
        app,
        ctx,
        view: None,
        next: None,
    };
    events.run_app(&mut desktop)?;
    Ok(())
}
struct Desktop {
    app: App,
    ctx: Context,
    view: Option<View>,
    next: Option<Instant>,
}
struct View {
    atlas: raster::Atlas,
    window: Arc<Window>,
    state: egui_winit::State,
    layer: Retained<CALayer>,
    root: Retained<CALayer>,
}
impl ApplicationHandler<Instant> for Desktop {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.view.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Yomu")
            .with_inner_size(LogicalSize::new(1120., 740.))
            .with_min_inner_size(LogicalSize::new(640., 400.));
        let window = Arc::new(events.create_window(attrs).unwrap());
        let RawWindowHandle::AppKit(handle) = window.window_handle().unwrap().as_raw() else {
            unreachable!()
        };
        let root: Retained<CALayer> = unsafe {
            let view: &AnyObject = handle.ns_view.cast().as_ref();
            let _: () = msg_send![view,setWantsLayer:Bool::YES];
            msg_send![view, layer]
        };
        let layer = CALayer::new();
        layer.setOpaque(true);
        root.addSublayer(&layer);

        let state = egui_winit::State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            events,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(2048),
        );
        self.view = Some(View {
            window,
            state,
            root,
            layer,
            atlas: Default::default(),
        });
    }
    fn user_event(&mut self, _: &ActiveEventLoop, deadline: Instant) {
        self.next = Some(self.next.map_or(deadline, |prev| prev.min(deadline)));
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(deadline) = self.next {
            if deadline > Instant::now() {
                events.set_control_flow(ControlFlow::WaitUntil(deadline));
                return;
            }
            if let Some(v) = &self.view {
                v.window.request_redraw();
            }
            self.next = None;
        }
        events.set_control_flow(ControlFlow::Wait);
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(v) = &mut self.view else { return };
        let window = &v.window;
        let response = v.state.on_window_event(window, &event);
        match event {
            WindowEvent::CloseRequested => {
                if self.app.dirty() {
                    self.app.guard(Navigate::Close);
                    window.request_redraw();
                } else {
                    events.exit();
                }
            }
            WindowEvent::RedrawRequested => {
                let size = window.inner_size();
                let (Some(w), Some(h)) = (
                    std::num::NonZeroU32::new(size.width),
                    std::num::NonZeroU32::new(size.height),
                ) else {
                    return;
                };

                let mut input = v.state.take_egui_input(window);
                egui_winit::update_viewport_info(
                    input.viewports.entry(ViewportId::ROOT).or_default(),
                    &self.ctx,
                    window,
                    false,
                );
                self.app.raw_input_hook(&self.ctx, &mut input);
                let output = self.ctx.run(input, |ctx| self.app.render(ctx));
                if self.app.closing {
                    events.exit();
                    return;
                }
                v.state
                    .handle_platform_output(window, output.platform_output);
                let meshes = self.ctx.tessellate(output.shapes, output.pixels_per_point);
                let width = w.get() as usize;
                let height = h.get() as usize;
                v.atlas.update(output.textures_delta);
                let Some(surface) = surface(width, height) else {
                    return;
                };
                let stride = surface.bytes_per_row() / 4;
                if stride < width
                    || surface.height() != height
                    || stride > surface.alloc_size() / 4 / height
                {
                    return;
                }
                let options = IOSurfaceLockOptions::empty();
                if unsafe { surface.lock(options, std::ptr::null_mut()) } != 0 {
                    return;
                }
                let pixels = unsafe {
                    std::slice::from_raw_parts_mut(
                        surface.base_address().cast::<u32>().as_ptr(),
                        stride * height,
                    )
                };
                v.atlas
                    .draw(pixels, stride, output.pixels_per_point, &meshes);
                if unsafe { surface.unlock(options, std::ptr::null_mut()) } != 0 {
                    return;
                }
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                v.layer.setFrame(v.root.bounds());
                v.layer.setContentsScale(window.scale_factor());
                unsafe {
                    v.layer.setContents(Some(surface.as_ref()));
                }
                CATransaction::commit();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                window.request_redraw()
            }
            _ => {
                if response.repaint {
                    window.request_redraw()
                }
            }
        }
    }
}

fn surface(width: usize, height: usize) -> Option<CFRetained<IOSurfaceRef>> {
    let keys = unsafe {
        [
            kIOSurfaceWidth,
            kIOSurfaceHeight,
            kIOSurfaceBytesPerElement,
            kIOSurfacePixelFormat,
        ]
    };
    let values = [
        width as i64,
        height as i64,
        4,
        i32::from_be_bytes(*b"BGRA") as i64,
    ]
    .map(CFNumber::new_i64);
    let properties = CFDictionary::from_slices(&keys, &values.each_ref().map(|v| &**v));
    unsafe { IOSurfaceRef::new(properties.as_ref()) }
}
