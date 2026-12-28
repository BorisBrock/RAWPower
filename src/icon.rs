//! The icon of the app.

use eframe::{
    egui::{ColorImage, Context, IconData, Id, TextureHandle, TextureOptions, Vec2, vec2},
    icon_data::from_png_bytes,
};

/// Size inside of the window. The texture has twice as many pixels, for
/// screens with a high resolution.
pub const SIZE: Vec2 = vec2(64.0, 64.0);

/// For the title bar and the task switcher.
pub fn for_window() -> IconData {
    decode(include_bytes!("../assets/icon-256.png"))
}

/// Loaded when it is needed first, and then kept.
pub fn texture(ctx: &Context) -> TextureHandle {
    let id = Id::new("app icon");
    if let Some(texture) = ctx.data(|data| data.get_temp(id)) {
        return texture;
    }
    let icon = decode(include_bytes!("../assets/icon-128.png"));
    let size = [icon.width as usize, icon.height as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    let texture = ctx.load_texture("app icon", image, TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

fn decode(png: &[u8]) -> IconData {
    from_png_bytes(png).expect("the icon is a valid PNG file")
}
