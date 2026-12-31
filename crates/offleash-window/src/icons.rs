//! The icons in the program: those of GPUI Kit's components, and a few more.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    ExtraIcons,
    [
        Camera,
        Circle,
        CircleCheck,
        CircleDot,
        Columns2,
        ExternalLink,
        Globe,
        LayoutList,
        MessageSquareText,
        MousePointer2,
        Pilcrow,
        Radio,
        RotateCw
    ]
);

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut icons = Assets.list(path)?;
        icons.extend(ExtraIcons.list(path)?);
        Ok(icons)
    }
}
