//! Shell icons: the shared fastframe Lucide set plus a few unmodified Lucide
//! outlines bundled in `assets/icons`. SVGs are white, so a tint colors them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureId, TextureOptions};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

fastframe_icons::icons! {
    /// Every icon the GUI shell draws.
    pub enum Icon {
        prefix: "wsd-icon-",
        directory: "../assets/icons/",
        Editor => lucide "square-pen",
        VirtualDeck => "layout-grid",
        Connections => "wifi",
        Offline => "wifi-off",
        Integrations => "plug",
        Plugins => "puzzle",
        Permissions => "shield-check",
        Settings => lucide "settings",
        Activity => "activity",
        Save => "save",
        Grip => "grip-vertical",
        Keyboard => "keyboard",
        Download => "download",
        Power => "power",
        Appearance => "palette",
        ArrowRight => "arrow-right",
        Bell => "bell",
        Filter => "list-filter",
        Key => "key-round",
        Server => "server",
        Laptop => "laptop",
        History => "history",
        Folder => "folder-open",
        Retry => "rotate-ccw",
        Layers => "layers",
        Globe => "globe",
        Help => "circle-help",
        Diagnostics => "stethoscope",
        Link => "link",
        Radio => "radio",
        Check => lucide "check",
        Plus => lucide "plus",
        Trash => lucide "trash-2",
        Pencil => lucide "pencil",
        Copy => lucide "copy",
        Close => lucide "x",
        ChevronDown => lucide "chevron-down",
        ChevronRight => lucide "chevron-right",
        ChevronLeft => lucide "chevron-left",
        ChevronUp => lucide "chevron-up",
        Info => lucide "info",
        Alert => lucide "circle-alert",
        Success => lucide "circle-check",
        Failure => lucide "circle-x",
        Clock => lucide "clock",
        Lock => lucide "lock",
        Eye => lucide "eye",
        EyeOff => lucide "eye-off",
        Refresh => lucide "refresh-cw",
        Search => lucide "search",
        More => lucide "ellipsis",
        External => lucide "external-link",
        User => lucide "user",
        Users => lucide "users",
        Phone => lucide "smartphone",
        Monitor => lucide "monitor",
        Disconnect => lucide "log-out",
        Play => lucide "play",
        Stop => lucide "square",
        Minus => lucide "minus",
    }
}

#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<(Icon, u32), TextureHandle>>>);

/// The icon's texture rasterized for `size` points at the current scale.
pub fn texture(ctx: &egui::Context, icon: Icon, size: f32) -> TextureId {
    let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let cache = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Cache>(egui::Id::NULL.with("wsd-icon-cache"))
            .clone()
    });
    let mut textures = cache.0.lock().unwrap_or_else(PoisonError::into_inner);
    textures
        .entry((icon, pixels))
        .or_insert_with(|| {
            ctx.load_texture(
                format!("wsd-icon-{icon:?}-{pixels}"),
                rasterize(icon.bytes(), pixels),
                TextureOptions::LINEAR,
            )
        })
        .id()
}

/// An `egui::Image` of the icon at `size` points, tinted `tint`.
pub fn image(ctx: &egui::Context, icon: Icon, size: f32, tint: Color32) -> egui::Image<'static> {
    egui::Image::from_texture(egui::load::SizedTexture::new(
        texture(ctx, icon, size),
        egui::vec2(size, size),
    ))
    .tint(tint)
}

/// Paints the icon centered in `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, tint: Color32) {
    let size = rect.width().min(rect.height());
    let texture = texture(painter.ctx(), icon, size);
    let square = Rect::from_center_size(rect.center(), egui::vec2(size, size));
    painter.image(
        texture,
        square,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

fn rasterize(svg: &[u8], pixels: u32) -> egui::ColorImage {
    let size = [pixels as usize, pixels as usize];
    let Ok(tree) = usvg::Tree::from_data(svg, &usvg::Options::default()) else {
        log::warn!("icon SVG could not be parsed");
        return egui::ColorImage::filled(size, Color32::TRANSPARENT);
    };
    let Some(mut pixmap) = Pixmap::new(pixels, pixels) else {
        return egui::ColorImage::filled(size, Color32::TRANSPARENT);
    };
    let scale = pixels as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    egui::ColorImage::from_rgba_premultiplied(size, pixmap.data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterizes_visible_pixels() {
        for icon in Icon::ALL {
            let image = rasterize(icon.bytes(), 32);
            assert_eq!(image.size, [32, 32]);
            assert!(
                image.pixels.iter().any(|pixel| pixel.a() > 0),
                "{icon:?} is empty"
            );
        }
    }

    #[test]
    fn textures_are_cached_per_icon_and_size() {
        let ctx = egui::Context::default();
        let first = texture(&ctx, Icon::Editor, 16.0);
        assert_eq!(texture(&ctx, Icon::Editor, 16.0), first);
        assert_ne!(texture(&ctx, Icon::Editor, 20.0), first);
        assert_ne!(texture(&ctx, Icon::Settings, 16.0), first);
    }
}
