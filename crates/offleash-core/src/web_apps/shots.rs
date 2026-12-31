//! Pictures of a page as it is now, to show to others: before and now in one picture.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::web_apps::acting::NotOne;
use crate::web_apps::connection::Connection;
use crate::web_apps::elements::{Place, Target};
use crate::web_apps::live::LivePage;

const COMPARISON: &str = include_str!("comparison.html");

/// What to take a picture of.
#[derive(Debug, Clone, PartialEq)]
pub enum ShotPart {
    /// What is on screen.
    Visible,
    /// Also what is further down.
    Whole,
    Element(Target),
    /// What an agent calls so, as in `Action`.
    Named(String),
}

/// Of one version.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    /// A PNG, in the letters of a message to the browser.
    picture: String,
    /// In pixels of the page. The picture has more.
    size: Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
struct Size {
    width: f64,
    height: f64,
}

/// How many pixels a picture has for each of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sharpness {
    pub wanted: f32,
    /// In pixels of the picture. It is less sharp when it would be larger.
    pub longest_side: f32,
}

impl Sharpness {
    fn for_size(self, size: Size) -> f64 {
        let longest = size.width.max(size.height).max(1.);
        f64::from(self.wanted).min(f64::from(self.longest_side) / longest)
    }
}

/// A part of a page, from its top left.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
struct Part {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl From<Place> for Part {
    fn from(place: Place) -> Self {
        Self {
            x: place.x.into(),
            y: place.y.into(),
            width: place.width.into(),
            height: place.height.into(),
        }
    }
}

impl Part {
    fn has(&self, other: &Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.width <= self.x + self.width
            && other.y + other.height <= self.y + self.height
    }
}

impl Shot {
    /// A picture of this version alone.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let picture = STANDARD.decode(&self.picture);
        picture.map_err(|error| error.to_string())
    }

    #[cfg(test)]
    pub(super) fn picture(&self) -> &str {
        &self.picture
    }
}

const LONGEST_SIDE_FOR_AGENT: f32 = 1568.;
/// Of pictures for agents.
const LONGEST_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// How to show two versions in one picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonKind {
    SideBySide,
    /// One above the other, for something wide and low.
    Stacked,
    /// The old version left of a line, and the new one right of it.
    Slider,
    /// The new version is see-through.
    Overlay,
    /// Only what differs has a colour.
    Difference,
}

impl ComparisonKind {
    /// Whether it uses the strength.
    pub fn has_strength(self) -> bool {
        matches!(self, Self::Slider | Self::Overlay)
    }
}

/// What is written in the picture, in the language of the user.
#[derive(Debug, Clone)]
pub struct ComparisonTexts {
    pub before: String,
    pub now: String,
    /// Where a version has nothing to show.
    pub missing: String,
}

/// A picture for others.
#[derive(Debug, Clone)]
pub struct Comparison {
    pub kind: ComparisonKind,
    /// From zero to one: where the line is, or how solid the new version is.
    pub strength: f32,
    pub sharpness: Sharpness,
}

/// Where the user normally keeps pictures.
pub fn pictures_folder() -> PathBuf {
    let folder = dirs::picture_dir().or_else(dirs::home_dir);
    folder.unwrap_or_default()
}

pub fn save_picture(file: &Path, picture: &[u8]) -> io::Result<()> {
    fs::write(file, picture)
}

/// A picture that an agent asked for, in files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPicture {
    /// As sharp as those of the user.
    pub file: PathBuf,
    /// The same for the agent to see, which can be smaller.
    pub seen: PathBuf,
    /// The page itself is larger than what the agent sees, so small text can be too small to read.
    pub is_small: bool,
}

impl Sharpness {
    /// AI models make a larger picture smaller themselves.
    pub fn for_agent(self) -> Self {
        Self {
            wanted: self.wanted,
            longest_side: self.longest_side.min(LONGEST_SIDE_FOR_AGENT),
        }
    }
}

/// How wide a PNG is. Zero for anything else.
fn width_of(picture: &[u8]) -> f32 {
    let read = png::Decoder::new(io::Cursor::new(picture)).read_info();
    read.map_or(0., |read| read.info().width as f32)
}

/// The last ones stay for a day, so the agent can still look at them. `seen` is the same picture for the agent.
pub fn save_picture_for_agent(
    data_folder: &Path,
    picture: &[u8],
    seen: &[u8],
    sharpness: Sharpness,
) -> io::Result<AgentPicture> {
    let folder = data_folder.join("agent-pictures");
    fs::create_dir_all(&folder)?;
    for file in fs::read_dir(&folder)?.flatten() {
        let changed = file.metadata().and_then(|about| about.modified());
        let age = changed.ok().and_then(|changed| changed.elapsed().ok());
        if age.is_some_and(|age| age > LONGEST_KEPT) {
            // Another program can have it open. It goes the next time.
            let _ = fs::remove_file(file.path());
        }
    }
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let name = time.unwrap_or_default().as_millis();
    let saved = AgentPicture {
        file: folder.join(format!("{name}.png")),
        seen: folder.join(format!("{name}-seen.png")),
        is_small: width_of(seen) * sharpness.wanted < width_of(picture),
    };
    save_picture(&saved.file, picture)?;
    save_picture(&saved.seen, seen)?;
    Ok(saved)
}

impl LivePage {
    /// Null when this version has no such element. The page doesn't notice, unless the part is larger than the screen.
    pub fn take_shot(&self, part: &ShotPart, sharpness: Sharpness) -> Result<Option<Shot>, String> {
        let page = self.ask("Page.getLayoutMetrics", json!({}))?;
        let view = |name: &str| page["cssLayoutViewport"][name].as_f64().unwrap_or_default();
        let screen = Part {
            x: view("pageX"),
            y: view("pageY"),
            width: view("clientWidth"),
            height: view("clientHeight"),
        };
        let part = match part {
            ShotPart::Visible => screen,
            ShotPart::Whole => serde_json::from_value(page["cssContentSize"].clone())
                .map_err(|error| error.to_string())?,
            ShotPart::Element(target) => match self.call("partOf", &[json!(target)]) {
                Some(part) => part,
                None => return Ok(None),
            },
            ShotPart::Named(name) => match self.find_named(name) {
                Ok(named) => named.place.into(),
                Err(NotOne::Nothing) => return Ok(None),
                Err(several) => return Err(several.describe(name)),
            },
        };
        // The page itself can be sharper than the screen it was made for already.
        let own = self.call_script("devicePixelRatio")?;
        let own = own.as_f64().filter(|own| *own > 0.).unwrap_or(1.);
        let size = Size {
            width: part.width,
            height: part.height,
        };
        let mut clip = json!(part);
        clip["scale"] = json!(sharpness.for_size(size) / own);
        // For this, the browser makes the page as large as the part for a moment, and open lists can close because of it.
        let is_larger = !screen.has(&part);
        let asked = json!({ "format": "png", "clip": clip, "captureBeyondViewport": is_larger });
        let mut picture = self.ask("Page.captureScreenshot", asked)?;
        let picture = picture["data"].take();
        let picture = picture.as_str().ok_or("it gave no picture")?.to_owned();
        Ok(Some(Shot { picture, size }))
    }

    fn call_script(&self, script: &str) -> Result<Value, String> {
        let asked = json!({ "expression": script, "returnByValue": true });
        let mut answer = self.ask("Runtime.evaluate", asked)?;
        Ok(answer["result"]["value"].take())
    }

    /// A PNG with both. The browser draws it in a page of its own, which nobody sees.
    pub fn compare_shots(
        &self,
        before: Option<&Shot>,
        now: Option<&Shot>,
        how: &Comparison,
        texts: &ComparisonTexts,
    ) -> Result<Vec<u8>, String> {
        let browser = self.browser();
        // Without a memory, and apart from what the page opens itself.
        let context = browser.ask(None, "Target.createBrowserContext", json!({}))?;
        let context = &context["browserContextId"];
        let drawn = draw_comparison(browser, context, before, now, how, texts);
        let closed = json!({ "browserContextId": context });
        browser.tell("", "Target.disposeBrowserContext", closed);
        drawn
    }
}

fn draw_comparison(
    browser: &Connection,
    context: &Value,
    before: Option<&Shot>,
    now: Option<&Shot>,
    how: &Comparison,
    texts: &ComparisonTexts,
) -> Result<Vec<u8>, String> {
    let page = json!({ "url": "about:blank", "browserContextId": context, "background": true });
    let page = browser.ask(None, "Target.createTarget", page)?;
    let page = json!({ "targetId": page["targetId"], "flatten": true });
    let attached = browser.ask(None, "Target.attachToTarget", page)?;
    let session = attached["sessionId"].as_str().ok_or("it has no page")?;
    let ask = |method: &str, params: Value| browser.ask(Some(session), method, params);

    let frame = ask("Page.getFrameTree", json!({}))?;
    let content = json!({ "frameId": frame["frameTree"]["frame"]["id"], "html": COMPARISON });
    ask("Page.setDocumentContent", content)?;
    let resize = |size: Size| {
        let size = json!({ "width": size.width, "height": size.height, "deviceScaleFactor": how.sharpness.for_size(size), "mobile": false });
        ask("Emulation.setDeviceMetricsOverride", size)
    };
    let side = |title: &str, shot: Option<&Shot>| {
        json!({
            "title": title, "missing": texts.missing, "picture": shot.map(|shot| &shot.picture),
            "width": shot.map_or(0., |shot| shot.size.width), "height": shot.map_or(0., |shot| shot.size.height),
        })
    };
    let asked = json!({
        "kind": how.kind, "strength": how.strength,
        "before": side(&texts.before, before), "now": side(&texts.now, now),
    });
    let script = json!({ "expression": format!("show({asked})"), "awaitPromise": true, "returnByValue": true });
    let mut shown = ask("Runtime.evaluate", script)?;
    let size: Size = serde_json::from_value(shown["result"]["value"].take())
        .map_err(|_| "the pictures could not be drawn".to_owned())?;
    resize(size)?;
    let part = json!({ "x": 0, "y": 0, "width": size.width, "height": size.height, "scale": 1 });
    let asked = json!({ "format": "png", "clip": part, "captureBeyondViewport": true });
    let picture = ask("Page.captureScreenshot", asked)?;
    let picture = STANDARD.decode(picture["data"].as_str().unwrap_or_default());
    picture.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_compare_is_drawn() {
        for kind in [
            ComparisonKind::SideBySide,
            ComparisonKind::Stacked,
            ComparisonKind::Slider,
            ComparisonKind::Overlay,
            ComparisonKind::Difference,
        ] {
            let name = json!(kind);
            // The page and the code have to use the same names.
            assert!(COMPARISON.contains(name.as_str().unwrap()), "{name}");
        }
    }
}
