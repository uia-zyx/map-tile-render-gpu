//! Deterministic, bounded world-pixel label placement and CPU RGBA compositing.
//! Allowlisted system font faces are loaded once, never from user-supplied paths.
//! Geometry still follows the selected GPU or CPU pipeline.
use anyhow::{bail, Context, Result};
use fontdue::{Font, FontSettings};
use rstar::{RTree, RTreeObject, AABB};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::tile::{Tile, MAX_ZOOM, ORIGIN, SIZE};

// Legacy query extent is unchanged. Wider layouts/offsets can exceed its
// bound, so extended appearance uses a larger independent halo and a
// conservative compound halo (point preselection + label selection).
pub const LABEL_QUERY_PADDING: f64 = 768.;
const EXTENDED_LABEL_PADDING: f64=1024.;
const EXTENDED_COMPOUND_PADDING: f64=2048.;
const MAX_TEXT_CHARS: usize = 96;
const MAX_WIDTH: i32 = 384;
const MAX_HEIGHT: i32 = 64;
const MAX_MULTILINE_HEIGHT: i32 = 192;
pub(crate) const MAX_CANDIDATES: usize = 8192;
const MAX_COLLISION_CHECKS: usize = 2_000_000;
const MAX_FONT_BYTES: u64 = 4 * 1024 * 1024;
#[path="labels_curve.rs"]
mod curved;
pub(crate) use curved::{CurvePath,CurveRun};
use curved::{CurvePlacement,CurveMaskCache};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    #[default]
    Auto,
    Point,
    Line,
    Polygon,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all="snake_case")]
pub enum LineLabelLayout {#[default] Tangent, FollowCurve}


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    #[default]
    #[serde(rename = "dejavu_sans")]
    DejaVuSans,
    #[serde(rename = "dejavu_serif")]
    DejaVuSerif,
    LiberationSans,
    LiberationSerif,
    NotoSans,
    #[serde(rename = "dejavu_sans_condensed")]
    DejaVuSansCondensed,
    #[serde(rename = "dejavu_serif_condensed")]
    DejaVuSerifCondensed,
    #[serde(rename = "dejavu_sans_mono")]
    DejaVuSansMono,
    LiberationMono,
    NotoSerif,
    #[serde(rename = "historical_ch122")]
    HistoricalCh122,
    #[serde(rename = "historical_t132")]
    HistoricalT132,
    #[serde(rename = "historical_p131")]
    HistoricalP131,
    #[serde(rename = "historical_p152")]
    HistoricalP152,
    #[serde(rename = "historical_d432")]
    HistoricalD432,
    #[serde(rename = "historical_do431")]
    HistoricalDo431,
    #[serde(rename = "historical_d231")]
    HistoricalD231,
    #[serde(rename = "historical_bm431")]
    HistoricalBm431,
    #[serde(rename = "historical_d431")]
    HistoricalD431,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontWeight {
    #[default]
    Regular,
    Bold,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSlant {
    #[default]
    Normal,
    Italic,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontFace {
    pub font_family: FontFamily,
    pub font_weight: FontWeight,
    pub font_slant: FontSlant,
}
const FAMILIES: [FontFamily; 19] = [
    FontFamily::DejaVuSans,
    FontFamily::DejaVuSerif,
    FontFamily::LiberationSans,
    FontFamily::LiberationSerif,
    FontFamily::NotoSans,
    FontFamily::DejaVuSansCondensed,
    FontFamily::DejaVuSerifCondensed,
    FontFamily::DejaVuSansMono,
    FontFamily::LiberationMono,
    FontFamily::NotoSerif,
    FontFamily::HistoricalCh122,
    FontFamily::HistoricalT132,
    FontFamily::HistoricalP131,
    FontFamily::HistoricalP152,
    FontFamily::HistoricalD432,
    FontFamily::HistoricalDo431,
    FontFamily::HistoricalD231,
    FontFamily::HistoricalBm431,
    FontFamily::HistoricalD431,
];
const WEIGHTS: [FontWeight; 2] = [FontWeight::Regular, FontWeight::Bold];
const SLANTS: [FontSlant; 2] = [FontSlant::Normal, FontSlant::Italic];
fn default_value<T: Default + PartialEq>(value: &T) -> bool {
    value == &T::default()
}

/// An extra field on its own centered line. Missing or invalid values omit
/// only that line, not the primary label.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LabelLine {
    pub field: String,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub field_format: Option<crate::style_expr::FieldFormat>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub json_path: Option<String>,
    #[serde(default, skip_serializing_if="String::is_empty")]
    pub suffix: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LabelBackground {
    pub color: [f32;4],
    pub padding: f32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LabelStyle {
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_format: Option<crate::style_expr::FieldFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json_path: Option<String>,
    #[serde(skip_serializing_if = "default_value")]
    pub font_family: FontFamily,
    #[serde(skip_serializing_if = "default_value")]
    pub font_weight: FontWeight,
    #[serde(skip_serializing_if = "default_value")]
    pub font_slant: FontSlant,
    pub size: f32,
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub extra_lines: Vec<LabelLine>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub background: Option<LabelBackground>,
    #[serde(skip_serializing_if="default_value")]
    pub offset_px: [f64;2],
    #[serde(skip_serializing_if="default_value")]
    pub angle_deg: f64,
    #[serde(skip_serializing_if="Option::is_none")]
    pub size_field: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub angle_field: Option<String>,
    pub color: [f32; 4],
    pub halo: [f32; 4],
    pub halo_width: f32,
    pub placement: Placement,
    #[serde(skip_serializing_if="default_value")]
    pub line_layout: LineLabelLayout,
    #[serde(skip_serializing_if="Option::is_none")]
    pub max_turn_deg: Option<f64>,
    pub suffix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority_field: Option<String>,
    /// Global line repeat distance in pixels; 0 means one at line midpoint.
    pub repeat_distance: f64,
    pub min_zoom: u8,
    pub max_zoom: u8,
}
impl Default for LabelStyle {
    fn default() -> Self {
        Self {
            field: "name".into(),
            field_format: None,
            json_path: None,
            font_family: FontFamily::default(),
            font_weight: FontWeight::default(),
            font_slant: FontSlant::default(),
            size: 14.,
            extra_lines: Vec::new(),
            background: None,
            offset_px: [0.,0.],
            angle_deg: 0.,
            size_field: None,
            angle_field: None,
            color: [0.12, 0.16, 0.18, 1.],
            halo: [1., 1., 1., 0.95],
            halo_width: 1.5,
            placement: Placement::Auto,
            line_layout: LineLabelLayout::Tangent,
            max_turn_deg: None,
            suffix: String::new(),
            priority_field: None,
            repeat_distance: 256.,
            min_zoom: 0,
            max_zoom: MAX_ZOOM,
        }
    }
}
impl LabelStyle {
    pub fn validate(&self) -> Result<()> {
        let field = |s: &str| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        if !field(&self.field)
            || self.priority_field.as_ref().is_some_and(|s| !field(s))
            || self.suffix.chars().count() > 16
            || self.suffix.chars().any(char::is_control)
            || !self.size.is_finite()
            || !(8. ..=32.).contains(&self.size)
            || !self.halo_width.is_finite()
            || !(0. ..=3.).contains(&self.halo_width)
            || !self.repeat_distance.is_finite()
            || !(self.repeat_distance == 0. || (96. ..=1024.).contains(&self.repeat_distance))
            || self.max_zoom > MAX_ZOOM
            || self.min_zoom > self.max_zoom
            || self
                .color
                .into_iter()
                .chain(self.halo)
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(&v))
        {
            bail!("invalid label style (field, size 8..32, halo 0..3, repeat 0 or 96..1024, valid colors/zoom)");
        }
        anyhow::ensure!(self.max_turn_deg.is_none_or(|v|v.is_finite()&&(5. ..=60.).contains(&v)),"line label maximum turn must be 5..60 degrees");
        if self.line_layout==LineLabelLayout::FollowCurve {
            anyhow::ensure!(self.placement==Placement::Line&&self.extra_lines.is_empty()&&self.background.is_none()&&self.angle_deg==0.&&self.angle_field.is_none(),
                "curved labels require line placement, a single line, no background and no custom rotation");
        }else{anyhow::ensure!(self.max_turn_deg.is_none(),"maximum turn is only for curved line labels");}
        anyhow::ensure!(self.extra_lines.len()<=2, "at most two additional label lines");
        for line in &self.extra_lines {
            anyhow::ensure!(field(&line.field) && line.suffix.chars().count()<=16
                && !line.suffix.chars().any(char::is_control), "invalid additional label field/suffix");
            if let Some(path)=&line.json_path {
                anyhow::ensure!(line.field_format.is_some(),"label JSON path requires explicit format");
                crate::style_expr::validate_field_path(path)?;
            }
            if line.field_format.is_some(){crate::style_expr::validate_field_path(&line.field)?;}
        }
        anyhow::ensure!(self.offset_px.iter().all(|v|v.is_finite()&&(-32. ..=32.).contains(v))
            && self.angle_deg.is_finite() && (-180. ..=180.).contains(&self.angle_deg),
            "invalid label displacement/rotation");
        if let Some(bg)=&self.background {
            anyhow::ensure!(bg.padding.is_finite()&&(0. ..=8.).contains(&bg.padding)
                && bg.color.iter().all(|v|v.is_finite()&&(0. ..=1.).contains(v)),
                "invalid label background");
        }
        for f in [&self.size_field,&self.angle_field].into_iter().flatten(){
            crate::style_expr::validate_field_path(f)?;
        }
        if let Some(path)=&self.json_path {
            anyhow::ensure!(self.field_format.is_some(),"label JSON path requires explicit format");
            crate::style_expr::validate_field_path(path)?;
        }
        if self.field_format.is_some(){crate::style_expr::validate_field_path(&self.field)?;}
        font(self.face())?;
        Ok(())
    }
    fn face(&self) -> FontFace {
        FontFace {
            font_family: self.font_family,
            font_weight: self.font_weight,
            font_slant: self.font_slant,
        }
    }
    pub fn active(&self, z: u8) -> bool {
        (self.min_zoom..=self.max_zoom).contains(&z) && self.color[3] > 0.
    }
    /// Resolve bounded numeric attributes; missing/out-of-range values keep
    /// the layer defaults rather than hiding or distorting the feature.
    pub(crate) fn size_for(&self, props:&geojson::JsonObject)->f32{
        self.number_for(props,self.size_field.as_deref(),8.,32.).map(|v|v as f32).unwrap_or(self.size)
    }
    pub(crate) fn angle_for(&self,props:&geojson::JsonObject)->f64{
        self.number_for(props,self.angle_field.as_deref(),-180.,180.).unwrap_or(self.angle_deg).to_radians()
    }
    fn number_for(&self, props:&geojson::JsonObject,field:Option<&str>,min:f64,max:f64)->Option<f64>{
        use crate::style_expr::FieldFormat;
        crate::style_expr::parse_field(props,field?,FieldFormat::Number,None)
            .as_f64().filter(|v|v.is_finite()&&(min..=max).contains(v))
    }
    pub(crate) fn query_padding(&self)->f64{
        if self.line_layout==LineLabelLayout::FollowCurve||!self.extra_lines.is_empty()||self.background.is_some()||self.offset_px!=[0.,0.]
            ||self.angle_deg!=0.||self.angle_field.is_some(){
            EXTENDED_LABEL_PADDING
        }else{LABEL_QUERY_PADDING}
    }
    pub(crate) fn source_padding(&self)->f64{
        // Curved labels are strictly single-line and Line placement, so no
        // point-preselection halo is needed. Their full shape is already
        // bounded by MAX_WIDTH and EXTENDED_LABEL_PADDING. Avoid doubling
        // the database search extent for every ordinary bent road label.
        if self.line_layout==LineLabelLayout::FollowCurve{return EXTENDED_LABEL_PADDING;}
        if self.query_padding()>LABEL_QUERY_PADDING{EXTENDED_COMPOUND_PADDING}else{LABEL_QUERY_PADDING}
    }
    pub(crate) fn displaced(&self,p:[f64;2])->[f64;2]{
        [p[0]+self.offset_px[0],p[1]+self.offset_px[1]]
    }
    pub(crate) fn append_lines(&self,primary:Option<String>,props:&geojson::JsonObject)->Option<String>{
        let mut lines=Vec::new();
        if let Some(t)=primary {lines.push(t);}
        for line in &self.extra_lines {
            let value=if let Some(format)=line.field_format {
                crate::style_expr::parse_field(props,&line.field,format,line.json_path.as_deref())
            }else{
                crate::geometry::feature_property(props,&line.field).cloned().unwrap_or(serde_json::Value::Null)
            };
            let value=if line.field_format.is_some() && value.is_boolean(){
                serde_json::Value::String(value.to_string())
            }else{value};
            if let Some(t)=label_value(&value,&line.suffix){lines.push(t);}
        }
        let text=lines.join("\n");
        (!text.is_empty()&&text.chars().count()<=MAX_TEXT_CHARS).then_some(text)
    }
    pub(crate) fn text_for_properties(&self,props:&geojson::JsonObject)->Option<String>{
        self.append_lines(self.primary_text_for_properties(props),props)
    }
    pub(crate) fn primary_text_for_properties(&self,props:&geojson::JsonObject)->Option<String>{
        if let Some(format)=self.field_format{
            let value=crate::style_expr::parse_field(props,&self.field,format,self.json_path.as_deref());
            if let serde_json::Value::Bool(b)=value{return self.text(&serde_json::Value::String(b.to_string()));}
            return self.text(&value);
        }
        crate::geometry::feature_property(props,&self.field).and_then(|v|self.text(v))
    }
    pub(crate) fn text(&self, value: &serde_json::Value) -> Option<String> {
        label_value(value,&self.suffix)
    }
}
fn label_value(value:&serde_json::Value,suffix:&str)->Option<String>{
        let text = match value {
            serde_json::Value::String(s) => s.trim().to_owned(),
            serde_json::Value::Number(n) => {
                // GDAL commonly emits integer contour heights as 100.0. Remove
                // the redundant decimal without rounding any non-integral value.
                let text = n.to_string();
                text.strip_suffix(".0").unwrap_or(&text).to_owned()
            }
            _ => return None,
        };
        if text.is_empty() || text.chars().any(char::is_control) {
            return None;
        }
        let text = text + suffix;
        (text.chars().count() <= MAX_TEXT_CHARS).then_some(text)
}
// Finite caches: at most 19*4 allowlisted face slots. Outline parsing is only
// necessary for the faces a map actually uses, not to advertise the catalog.
type FontSlot = OnceLock<std::result::Result<Font, String>>;
const FONT_COUNT: usize = FAMILIES.len() * WEIGHTS.len() * SLANTS.len();
static FONTS: OnceLock<[FontSlot; FONT_COUNT]> = OnceLock::new();
type PreviewSlot = OnceLock<std::result::Result<Vec<u8>, String>>;
static FONT_PREVIEWS: OnceLock<[PreviewSlot; FONT_COUNT]> = OnceLock::new();
static FONT_CATALOG: OnceLock<Vec<FontFace>> = OnceLock::new();
fn font_index(face: FontFace) -> usize {
    face.font_family as usize * 4 + face.font_weight as usize * 2 + face.font_slant as usize
}
fn font_slot(face: FontFace) -> &'static FontSlot {
    &FONTS.get_or_init(|| std::array::from_fn(|_| OnceLock::new()))[font_index(face)]
}
// Historical fonts are operator-provided files only. The fixed basename and
// native face prevent projects from supplying font paths or requesting a
// manufactured bold/italic variant. Bytes are frozen for this process.
fn historical_face(family: FontFamily) -> Option<(&'static str, FontWeight, FontSlant)> {
    Some(match family {
        FontFamily::HistoricalCh122 => ("Ch122.ttf", FontWeight::Bold, FontSlant::Normal),
        FontFamily::HistoricalT132 => ("T132.ttf", FontWeight::Bold, FontSlant::Normal),
        FontFamily::HistoricalP131 => ("P131.ttf", FontWeight::Regular, FontSlant::Normal),
        FontFamily::HistoricalP152 => ("P152.ttf", FontWeight::Bold, FontSlant::Normal),
        FontFamily::HistoricalD432 => ("D432.ttf", FontWeight::Bold, FontSlant::Italic),
        FontFamily::HistoricalDo431 => ("Do431.ttf", FontWeight::Regular, FontSlant::Italic),
        FontFamily::HistoricalD231 => ("D231.ttf", FontWeight::Regular, FontSlant::Normal),
        FontFamily::HistoricalBm431 => ("Bm431.ttf", FontWeight::Regular, FontSlant::Italic),
        FontFamily::HistoricalD431 => ("D431.ttf", FontWeight::Regular, FontSlant::Italic),
        _ => return None,
    })
}
type HistoricalSlot=OnceLock<std::result::Result<Vec<u8>,String>>;
static HISTORICAL_BYTES:OnceLock<[HistoricalSlot;FONT_COUNT]>=OnceLock::new();
fn read_historical_font(root:&std::path::Path, basename:&str)->Result<Vec<u8>> {
    use std::io::Read;
    // Operator-supplied directory, never user/request-controlled; reject
    // symlink directories/files and irregular files before reading bytes.
    let meta=std::fs::symlink_metadata(root).context("historical font directory unavailable")?;
    anyhow::ensure!(meta.is_dir()&&!meta.file_type().is_symlink(),"invalid historical font directory");
    let path=root.join(basename);
    let meta=std::fs::symlink_metadata(&path).context("historical font file unavailable")?;
    anyhow::ensure!(meta.is_file()&&!meta.file_type().is_symlink()&&meta.len()<=MAX_FONT_BYTES,"invalid historical font file");
    let file=std::fs::File::open(path)?;
    let mut bytes=Vec::new();
    file.take(MAX_FONT_BYTES+1).read_to_end(&mut bytes)?;
    anyhow::ensure!(!bytes.is_empty()&&bytes.len() as u64<=MAX_FONT_BYTES,"historical font exceeds size budget");
    Ok(bytes)
}
fn historical_data(face:FontFace)->Result<&'static [u8]> {
    let (basename,weight,slant)=historical_face(face.font_family).context("not a historical face")?;
    anyhow::ensure!(face.font_weight==weight&&face.font_slant==slant,"historical font has one exact weight/slant");
    HISTORICAL_BYTES.get_or_init(||std::array::from_fn(|_|OnceLock::new()))[font_index(face)]
        .get_or_init(||{
            let root=std::env::var_os("MAP_HISTORICAL_FONT_DIR").map(std::path::PathBuf::from)
                .unwrap_or_else(||std::path::PathBuf::from("store/style/fonts/historical"));
            read_historical_font(&root,basename).map_err(|e|e.to_string())
        }).as_ref().map(Vec::as_slice).map_err(|e|anyhow::anyhow!("requested historical font {basename}: {e}"))
}
/// SHA-256 from the official TopoFonts 1.1.9 archive, downloaded through
/// the publisher link. The binaries are not redistributed. Only an exact
/// hash match is identified as this verified release; other valid mounted
/// files remain local choices rather than claiming historical provenance.
fn official_historical_version(face:FontFace)->Option<&'static str>{
    use sha2::{Digest,Sha256};
    let (basename,_,_)=historical_face(face.font_family)?;
    let expected=match basename {
        "Bm431.ttf"=>"39263deac2728a26783581da0e6694c252df6fbd18c09085bc8f9c9434f87355",
        "Ch122.ttf"=>"44daf50dafc7a4598a0a083d4f99ee68c15ede3307a117061cec4164d6af06ec",
        "D231.ttf"=>"88704c6b4f14d54e3af42cb19dd53803d09d6b70617cb5c6897057849a387208",
        "D431.ttf"=>"941a0d6c8ce53ea5477b07a655e67f10519f313186a84f6296e5cb83962eb428",
        "D432.ttf"=>"b51501d7354f62197082c4e227fcb6eda552814b732c5648ce2fe18d5343221c",
        "Do431.ttf"=>"88e8c81780c7d5812eb7a47c873348c32e8d2abe4648171c5adb1258d610cce9",
        "P131.ttf"=>"c05feae45f64263187c088996c2f38de30c08b1371e644a615722e8aa4e532db",
        "P152.ttf"=>"fedbeaedbdeeaf91e1c5c04d2471f300c029be328361b3a17002b4b58b4ca292",
        "T132.ttf"=>"0914db33fff9c244b6ce5c4311cf50b9d797e85d4cccab15ad5b941580ce8461",
        _=>return None,
    };
    let bytes=historical_data(face).ok()?;
    let actual=Sha256::digest(bytes);
    let actual=actual.iter().map(|b|format!("{b:02x}")).collect::<String>();
    (actual==expected).then_some("TopoFonts 1.1.9 / 5.1")
}
/// Persistent image caches also include the exact frozen local font bytes;
/// substituting a file at restart can never reuse stale historical labels.
pub fn historical_font_fingerprint()->&'static [u8;32] {
    use sha2::{Digest,Sha256};
    static DIGEST:OnceLock<[u8;32]>=OnceLock::new();
    DIGEST.get_or_init(||{
        let mut h=Sha256::new();
        for family in FAMILIES {
            if let Some((basename,font_weight,font_slant))=historical_face(family) {
                h.update(basename.as_bytes());
                if let Ok(bytes)=historical_data(FontFace{font_family:family,font_weight,font_slant}) {
                    h.update((bytes.len() as u64).to_le_bytes());h.update(bytes);
                }else{h.update(0u64.to_le_bytes());}
            }
        }
        h.finalize().into()
    })
}
#[derive(Clone,Copy,Debug)]
pub enum HistoricalRole { MajorCity,Town,Village,Secondary,SecondaryBold,Water,Terrain,Station,SettlementItalic,Elevation }
/// Resolve a built-in preset once, selecting actual installed historical
/// files only when complete. The fallback is an ordinary named open font,
/// never advertised as a Panorama file; explicit historical styles remain strict.
pub fn historical_font(role:HistoricalRole)->FontFace {
    use HistoricalRole::*;
    let (family,fallback,weight,slant)=match role {
        MajorCity=>(FontFamily::HistoricalCh122,FontFamily::DejaVuSansCondensed,FontWeight::Bold,FontSlant::Normal),
        Town|Village|Elevation=>(FontFamily::HistoricalT132,FontFamily::LiberationSerif,FontWeight::Bold,FontSlant::Normal),
        Secondary=>(FontFamily::HistoricalP131,FontFamily::LiberationSans,FontWeight::Regular,FontSlant::Normal),
        SecondaryBold=>(FontFamily::HistoricalP152,FontFamily::LiberationSans,FontWeight::Bold,FontSlant::Normal),
        Water=>(FontFamily::HistoricalBm431,FontFamily::LiberationSerif,FontWeight::Regular,FontSlant::Italic),
        Terrain=>(FontFamily::HistoricalD431,FontFamily::LiberationSerif,FontWeight::Regular,FontSlant::Italic),
        Station=>(FontFamily::HistoricalD231,FontFamily::LiberationSerif,FontWeight::Regular,FontSlant::Normal),
        SettlementItalic=>(FontFamily::HistoricalD432,FontFamily::LiberationSerif,FontWeight::Bold,FontSlant::Italic),
    };
    let selected=FontFace{font_family:family,font_weight:weight,font_slant:slant};
    if official_historical_version(selected).is_some()&&font(selected).is_ok(){return selected;}
    if matches!(role,SettlementItalic){
        let stem=FontFace{font_family:FontFamily::HistoricalDo431,font_weight:FontWeight::Regular,font_slant:FontSlant::Italic};
        if official_historical_version(stem).is_some()&&font(stem).is_ok(){return stem;}
    }
    FontFace{font_family:fallback,font_weight:weight,font_slant:slant}
}
fn font_data(face: FontFace) -> Result<Vec<u8>> {
    if historical_face(face.font_family).is_some(){return Ok(historical_data(face)?.to_vec());}
    use std::io::Read;
    let (dirs, stem, suffixes): (&[&str], &str, [&str; 4]) = match face.font_family {
        FontFamily::DejaVuSans => (
            &["dejavu"],
            "DejaVuSans",
            ["", "-Oblique", "-Bold", "-BoldOblique"],
        ),
        FontFamily::DejaVuSerif => (
            &["dejavu"],
            "DejaVuSerif",
            ["", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::LiberationSans => (
            &["liberation2", "liberation"],
            "LiberationSans",
            ["-Regular", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::LiberationSerif => (
            &["liberation2", "liberation"],
            "LiberationSerif",
            ["-Regular", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::DejaVuSansCondensed => (
            &["dejavu"],
            "DejaVuSansCondensed",
            ["", "-Oblique", "-Bold", "-BoldOblique"],
        ),
        FontFamily::DejaVuSerifCondensed => (
            &["dejavu"],
            "DejaVuSerifCondensed",
            ["", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::DejaVuSansMono => (
            &["dejavu"],
            "DejaVuSansMono",
            ["", "-Oblique", "-Bold", "-BoldOblique"],
        ),
        FontFamily::LiberationMono => (
            &["liberation2", "liberation"],
            "LiberationMono",
            ["-Regular", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::NotoSerif => (
            &["noto"],
            "NotoSerif",
            ["-Regular", "-Italic", "-Bold", "-BoldItalic"],
        ),
        FontFamily::NotoSans => (
            &["noto"],
            "NotoSans",
            ["-Regular", "-Italic", "-Bold", "-BoldItalic"],
        ),
        _ => unreachable!("historical faces resolved above"),
    };
    let suffix = suffixes[face.font_weight as usize * 2 + face.font_slant as usize];
    let file = dirs.iter().find_map(|dir|std::fs::File::open(format!("/usr/share/fonts/truetype/{dir}/{stem}{suffix}.ttf")).ok())
        .with_context(||format!("requested font {face:?} unavailable; install the corresponding licensed system package"))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_FONT_BYTES {
        bail!("invalid label font file");
    }
    let mut data = Vec::new();
    file.take(MAX_FONT_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FONT_BYTES {
        bail!("font exceeds size budget");
    }
    Ok(data)
}
// Shape and rasterize from the same frozen allowlisted bytes, so glyph IDs
// remain valid even if an operator later replaces a font on disk.
static FONT_BYTES:OnceLock<[OnceLock<std::result::Result<Vec<u8>,String>>;FONT_COUNT]>=OnceLock::new();
fn frozen_font_data(face:FontFace)->Result<&'static [u8]>{
    FONT_BYTES.get_or_init(||std::array::from_fn(|_|OnceLock::new()))[font_index(face)]
        .get_or_init(||font_data(face).map_err(|e|e.to_string())).as_ref().map(Vec::as_slice).map_err(|e|anyhow::anyhow!("{e}"))
}
fn font(face: FontFace) -> Result<&'static Font> {
    font_slot(face)
        .get_or_init(|| {
            let read = || -> Result<Font> {
                let loaded = Font::from_bytes(frozen_font_data(face)?.to_vec(), FontSettings::default())
                    .map_err(anyhow::Error::msg)?;
                if basic_label_chars().any(|ch| loaded.lookup_glyph_index(ch) == 0) {
                    bail!("font lacks required basic Latin or Cyrillic glyphs");
                }
                Ok(loaded)
            };
            read().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))
}
const PREVIEW_TEXT: &str = "Москва · Atlas 123";
/// Only the inspected basic alphabets/numerals and preview glyphs are advertised.
/// No language-complete or complex-script shaping claim.
fn basic_label_chars() -> impl Iterator<Item = char> {
    ('А'..='я')
        .chain(['Ё', 'ё'])
        .chain('A'..='Z')
        .chain('a'..='z')
        .chain('0'..='9')
        .chain(['·'])
}
fn catalog_face(face: FontFace) -> bool {
    let Ok(data) = font_data(face) else {
        return false;
    };
    let Ok(parsed) = ttf_parser::Face::parse(&data, 0) else {
        return false;
    };
    // Cheap cmap/outline-presence probe; fontdue still validates and prepares
    // complete glyph outlines if a face is applied. No missing-face fallback.
    basic_label_chars().all(|ch| {
        parsed
            .glyph_index(ch)
            .is_some_and(|id| id.0 != 0 && parsed.glyph_bounding_box(id).is_some())
    })
}
/// Installed allowlisted faces with structurally parseable metadata and basic
/// Cyrillic coverage, without eagerly preparing every glyph in fontdue.
/// If a later full parse fails, omit that face too; validation remains strict.
pub fn available_fonts() -> Vec<FontFace> {
    FONT_CATALOG
        .get_or_init(|| {
            let mut result = Vec::new();
            for font_family in FAMILIES {
                for font_weight in WEIGHTS {
                    for font_slant in SLANTS {
                        let face = FontFace {
                            font_family,
                            font_weight,
                            font_slant,
                        };
                        if catalog_face(face) && (historical_face(face.font_family).is_none() || font(face).is_ok()) {
                            result.push(face);
                        }
                    }
                }
            }
            result
        })
        .iter()
        .copied()
        .filter(|face| !font_slot(*face).get().is_some_and(|r| r.is_err()))
        .collect()
}

/// Metadata for the same finite, actually installed faces used by the renderer.
#[derive(Clone, Debug, Serialize)]
pub struct FontCatalogEntry {
    pub face: FontFace,
    pub family_name: &'static str,
    pub category: &'static str,
    pub package: &'static str,
    pub license: &'static str,
    pub scripts: [&'static str; 2],
    #[serde(skip_serializing_if="Option::is_none")]
    pub installed_name: Option<String>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub verified_release: Option<&'static str>,
}
fn font_metadata(face: FontFace) -> FontCatalogEntry {
    let (family_name, category, package, license) = match face.font_family {
        FontFamily::DejaVuSans => (
            "DejaVu Sans",
            "sans",
            "fonts-dejavu-core / fonts-dejavu-extra",
            "Bitstream Vera / DejaVu",
        ),
        FontFamily::DejaVuSerif => (
            "DejaVu Serif",
            "serif",
            "fonts-dejavu-core / fonts-dejavu-extra",
            "Bitstream Vera / DejaVu",
        ),
        FontFamily::DejaVuSansCondensed => (
            "DejaVu Sans Condensed",
            "condensed",
            "fonts-dejavu-extra",
            "Bitstream Vera / DejaVu",
        ),
        FontFamily::DejaVuSerifCondensed => (
            "DejaVu Serif Condensed",
            "condensed",
            "fonts-dejavu-extra",
            "Bitstream Vera / DejaVu",
        ),
        FontFamily::DejaVuSansMono => (
            "DejaVu Sans Mono",
            "mono",
            "fonts-dejavu-core / fonts-dejavu-extra",
            "Bitstream Vera / DejaVu",
        ),
        FontFamily::LiberationSans => (
            "Liberation Sans",
            "sans",
            "fonts-liberation2",
            "SIL OFL 1.1",
        ),
        FontFamily::LiberationSerif => (
            "Liberation Serif",
            "serif",
            "fonts-liberation2",
            "SIL OFL 1.1",
        ),
        FontFamily::LiberationMono => (
            "Liberation Mono",
            "mono",
            "fonts-liberation2",
            "SIL OFL 1.1",
        ),
        FontFamily::NotoSans => ("Noto Sans", "sans", "fonts-noto-core", "SIL OFL 1.1"),
        FontFamily::NotoSerif => ("Noto Serif", "serif", "fonts-noto-core", "SIL OFL 1.1"),
        FontFamily::HistoricalCh122 => ("Local Ч-122", "condensed", "Operator-provided Ch122.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalT132 => ("Local Т-132", "condensed", "Operator-provided T132.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalP131 => ("Local Р-131", "sans", "Operator-provided P131.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalP152 => ("Local Р-152", "sans", "Operator-provided P152.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalD432 => ("Local Д-432", "sans", "Operator-provided D432.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalDo431 => ("Local До-431", "sans", "Operator-provided Do431.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalD231 => ("Local Д-231", "serif", "Operator-provided D231.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalBm431 => ("Local Бм-431", "serif", "Operator-provided Bm431.ttf", "Verify publisher license; not bundled"),
        FontFamily::HistoricalD431 => ("Local Д-431", "sans", "Operator-provided D431.ttf", "Verify publisher license; not bundled"),
    };
    FontCatalogEntry {
        face,
        family_name,
        category,
        package,
        license,
        scripts: ["Latn", "Cyrl"],
        verified_release: official_historical_version(face),
        installed_name: historical_face(face.font_family).and_then(|_|font(face).ok()?.name().filter(|n|!n.is_empty()&&n.chars().count()<=96&&!n.chars().any(char::is_control)).map(str::to_owned)),
    }
}
pub fn font_catalog() -> Vec<FontCatalogEntry> {
    available_fonts().into_iter().map(font_metadata).collect()
}
/// Fixed text/size, exact renderer font, bounded cache (49 installed faces max).
/// Requests cannot supply arbitrary text, paths, fonts, dimensions or URLs.
pub fn font_preview(face: FontFace) -> Result<Vec<u8>> {
    let slot =
        &FONT_PREVIEWS.get_or_init(|| std::array::from_fn(|_| OnceLock::new()))[font_index(face)];
    let preview = slot.get_or_init(|| {
        let render = || -> Result<Vec<u8>> {
            let style = LabelStyle {
                font_family: face.font_family,
                font_weight: face.font_weight,
                font_slant: face.font_slant,
                size: 22.,
                halo_width: 0.,
                ..LabelStyle::default()
            };
            style.validate()?;
            let layout = TextLayout::new(PREVIEW_TEXT, &style)?
                .context("font preview exceeds layout budget")?;
            let (w, h) = (layout.width as usize, layout.height as usize);
            let (width, height) = (384usize, 48usize);
            if w + 4 > width || h > height {
                bail!("font preview is too large");
            }
            let (text, _) = layout.masks(&style)?;
            let mut image = image::RgbaImage::new(width as u32, height as u32);
            for y in 0..h {
                for x in 0..w {
                    image.put_pixel(
                        (x + 4) as u32,
                        (y + (height - h) / 2) as u32,
                        image::Rgba([31, 41, 46, text[y * w + x]]),
                    );
                }
            }
            // Text layout includes a two-pixel pad; the maximum preview width
            // also leaves four pixels for the left inset.
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image).write_to(&mut out, image::ImageFormat::Png)?;
            Ok(out.into_inner())
        };
        render().map_err(|e| e.to_string())
    });
    preview
        .as_ref()
        .map(Clone::clone)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// One global XYZ pixel grid, independent of which tile was requested.
pub fn world_pixel(z: u8, p: [f64; 2]) -> [f64; 2] {
    let n = (1u64 << z) as f64 * SIZE as f64 / (2. * ORIGIN);
    [(p[0] + ORIGIN) * n, (ORIGIN - p[1]) * n]
}
pub(crate) fn tile_origin(tile: Tile) -> [f64; 2] {
    [tile.x as f64 * SIZE as f64, tile.y as f64 * SIZE as f64]
}
pub(crate) fn tile_search_rect(tile: Tile, padding:f64) -> [f64; 4] {
    let [x, y] = tile_origin(tile);
    [
        x - padding,
        y - padding,
        x + tile.size() as f64 + padding,
        y + tile.size() as f64 + padding,
    ]
}
pub(crate) fn point_in_rect(p: [f64; 2], r: [f64; 4]) -> bool {
    p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3]
}
#[derive(Clone, Debug)]
pub(crate) struct Glyph {
    ch: char,
    x: i32,
    y: i32,
    width: usize,
    height: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct TextLayout {
    glyphs: Vec<Glyph>,
    pub width: i32,
    pub height: i32,
    size: f32,
}
impl TextLayout {
    pub(crate) fn new(text: &str, s: &LabelStyle) -> Result<Option<Self>> {
        Self::new_sized(text,s,s.size)
    }
    pub(crate) fn new_sized(text:&str,s:&LabelStyle,size:f32)->Result<Option<Self>>{
        let lines:Vec<&str>=text.split('\n').collect();
        if lines.len()==1 {return Self::single_line(text,s,size);}
        if lines.len()>3||text.chars().count()>MAX_TEXT_CHARS {return Ok(None);}
        let mut parts=Vec::new();
        for line in lines{
            let Some(layout)=Self::single_line(line,s,size)? else{return Ok(None);};
            parts.push(layout);
        }
        let width=parts.iter().map(|p|p.width).max().unwrap_or(0);
        let height=parts.iter().map(|p|p.height).sum::<i32>();
        if !(1..=MAX_MULTILINE_HEIGHT).contains(&height){return Ok(None);}
        let mut glyphs=Vec::new();let mut top=0;
        for mut part in parts{
            for g in &mut part.glyphs {g.x+=(width-part.width)/2;g.y+=top;}
            top+=part.height;glyphs.extend(part.glyphs);
        }
        Ok(Some(Self{glyphs,width,height,size}))
    }
    fn single_line(text:&str,s:&LabelStyle,size:f32)->Result<Option<Self>>{
        let font = font(s.face())?;
        let halo = s.halo_width;
        let mut pen = 0f32;
        let mut previous = None;
        let mut glyphs = Vec::new();
        let mut lo = [i32::MAX; 2];
        let mut hi = [i32::MIN; 2];
        for ch in text.chars() {
            if let Some(prev) = previous {
                pen += font.horizontal_kern(prev, ch, size).unwrap_or(0.);
            }
            let m = font.metrics(ch, size);
            let x = pen.round() as i32 + m.xmin;
            let y = -m.ymin - m.height as i32;
            if m.width > 0 && m.height > 0 {
                lo[0] = lo[0].min(x);
                lo[1] = lo[1].min(y);
                hi[0] = hi[0].max(x + m.width as i32);
                hi[1] = hi[1].max(y + m.height as i32);
                glyphs.push(Glyph {
                    ch,
                    x,
                    y,
                    width: m.width,
                    height: m.height,
                });
            }
            pen += m.advance_width;
            previous = Some(ch);
            if pen > MAX_WIDTH as f32 + 32. {
                return Ok(None);
            }
        }
        if glyphs.is_empty() {
            return Ok(None);
        }
        let pad = halo.ceil() as i32 + 2 + s.background.as_ref().map_or(0,|bg|bg.padding.ceil() as i32);
        let width = hi[0] - lo[0] + 2 * pad;
        let height = hi[1] - lo[1] + 2 * pad;
        // An over-budget string is omitted (not clipped or partially
        // repeated by tile); normal long names up to 384px stay intact.
        if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height) {
            return Ok(None);
        }
        for g in &mut glyphs {
            g.x += pad - lo[0];
            g.y += pad - lo[1];
        }
        Ok(Some(Self {
            glyphs,
            width,
            height,
            size,
        }))
    }
    fn masks(&self, s: &LabelStyle) -> Result<(Vec<u8>, Vec<u8>)> {
        let kernel = HaloKernel::for_style(s);
        self.masks_with_kernel(s, kernel.as_ref())
    }
    fn masks_with_kernel(&self, s: &LabelStyle, kernel: Option<&HaloKernel>) -> Result<(Vec<u8>, Vec<u8>)> {
        let font = font(s.face())?;
        let w = self.width as usize;
        let h = self.height as usize;
        let mut text = vec![0u8; w * h];
        for g in &self.glyphs {
            let (m, bitmap) = font.rasterize(g.ch, self.size);
            debug_assert_eq!((m.width, m.height), (g.width, g.height));
            for y in 0..g.height {
                for x in 0..g.width {
                    let i = (g.y as usize + y) * w + g.x as usize + x;
                    text[i] = text[i].max(bitmap[y * g.width + x]);
                }
            }
        }
        let halo = kernel.map_or_else(|| vec![0; text.len()], |k| k.dilate(&text, w, h));
        Ok((text, halo))
    }
}
// Exactly the existing antialiased morphological maximum, but sparse and
// with the small finite radial kernel prepared once for a label paint pass.
// Round is monotone on these finite nonnegative values, so
// round(max(a * k)) == max(round(a * k)). Zero sources and weights cannot
// contribute. No change to glyph rasterization, placement or compositing.
struct HaloTap {
    dx: i32,
    dy: i32,
    alpha: [u8; 256],
}
struct HaloKernel {
    radius: i32,
    taps: Vec<HaloTap>,
}
impl HaloKernel {
    fn for_style(s: &LabelStyle) -> Option<Self> {
        (s.halo_width > 0. && s.halo[3] > 0.).then(|| Self::new(s.halo_width))
    }
    fn new(width: f32) -> Self {
        debug_assert!(width.is_finite() && (0. ..=3.).contains(&width));
        let radius = width.ceil() as i32;
        let mut taps = Vec::new();
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let k = (width + 0.5 - (dx as f32).hypot(dy as f32)).clamp(0., 1.);
                if k > 0. {
                    taps.push(HaloTap {
                        dx,
                        dy,
                        alpha: std::array::from_fn(|a| (a as f32 * k).round() as u8),
                    });
                }
            }
        }
        Self { radius, taps }
    }
    fn dilate(&self, text: &[u8], w: usize, h: usize) -> Vec<u8> {
        debug_assert_eq!(text.len(), w * h);
        let mut halo = vec![0u8; text.len()];
        // The layout has a margin of ceil(halo_width)+2 px. Real glyph
        // coverage is ordinarily interior; clipped synthetic masks still
        // use the explicit boundary path below.
        for (y, row) in text.chunks_exact(w).enumerate() {
            for (x, alpha) in row.iter().copied().enumerate() {
                if alpha == 0 { continue; }
                let x = x as i32;
                let y = y as i32;
                if x >= self.radius && y >= self.radius
                    && x + self.radius < w as i32 && y + self.radius < h as i32 {
                    for tap in &self.taps {
                        let j = (y + tap.dy) as usize * w + (x + tap.dx) as usize;
                        halo[j] = halo[j].max(tap.alpha[alpha as usize]);
                    }
                } else {
                    for tap in &self.taps {
                        let xx = x + tap.dx;
                        let yy = y + tap.dy;
                        if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                            let j = yy as usize * w + xx as usize;
                            halo[j] = halo[j].max(tap.alpha[alpha as usize]);
                        }
                    }
                }
            }
        }
        halo
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub anchor: [f64; 2],
    pub angle: f64,
    pub text: String,
    pub priority: f64,
    pub key: u64,
    pub owner: Option<usize>,
    pub layout: std::sync::Arc<TextLayout>,
    pub bounds: AABB<[f64; 2]>,
    curve: Option<CurvePlacement>,
}
impl Candidate {
    pub(crate) fn new(
        anchor: [f64; 2],
        angle: f64,
        text: String,
        priority: f64,
        key: u64,
        layout: std::sync::Arc<TextLayout>,
    ) -> Self {
        // Horizontal glyph masks have already been antialiased by fontdue.
        // Align their top-left to the global pixel grid so a second bilinear
        // resample does not soften small stems. Odd-sized masks need a
        // half-pixel centre, even-sized masks an integer centre. Rotation
        // retains quarter-pixel placement and the existing inverse sampling.
        // The global grid (not local tile origin) keeps adjacent tiles exact.
        let anchor = if angle.abs() <= f64::EPSILON {
            let half = [layout.width as f64 / 2., layout.height as f64 / 2.];
            [(anchor[0] - half[0]).round() + half[0],
             (anchor[1] - half[1]).round() + half[1]]
        } else {
            anchor.map(|p| (p * 4.).round() / 4.)
        };
        let (sin, cos) = angle.sin_cos();
        let width = (cos.abs() * layout.width as f64 + sin.abs() * layout.height as f64) / 2. + 2.;
        let height = (sin.abs() * layout.width as f64 + cos.abs() * layout.height as f64) / 2. + 2.;
        Self {
            anchor,
            angle,
            text,
            priority,
            key,
            owner: None,
            layout,
            bounds: AABB::from_corners(
                [anchor[0] - width, anchor[1] - height],
                [anchor[0] + width, anchor[1] + height],
            ),
            curve:None,
        }
    }
    pub(crate) fn new_curve(curve:CurvePlacement,text:String,priority:f64,key:u64,run:&CurveRun)->Self{
        let layout=std::sync::Arc::new(TextLayout{glyphs:Vec::new(),width:run.width,height:run.height,size:run.size});
        Self{anchor:curve.anchor,angle:curve.angle,text,priority,key,owner:None,layout,bounds:curve.bounds,curve:Some(curve)}
    }
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        // Higher configured priority wins. A complete stable tie-break (not
        // source iteration order) also gives duplicate features one identity.
        other
            .priority
            .total_cmp(&self.priority)
            .then_with(|| self.key.cmp(&other.key))
            .then_with(|| self.anchor[0].total_cmp(&other.anchor[0]))
            .then_with(|| self.anchor[1].total_cmp(&other.anchor[1]))
            .then_with(|| self.angle.total_cmp(&other.angle))
            .then_with(|| self.text.cmp(&other.text))
    }
}
#[derive(Clone)]
struct Entry {
    index: usize,
    bounds: AABB<[f64; 2]>,
}
impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
pub(crate) fn paint_candidates(
    candidates: Vec<Candidate>,
    s: &LabelStyle,
    origin: [f64; 2],
    width: usize,
    height: usize,
    rgba: &mut [u8],
) -> Result<usize> {
    paint_candidates_with_buffer(candidates, s, 0., origin, width, height, rgba)
}

pub(crate) fn paint_candidates_with_buffer(
    mut candidates: Vec<Candidate>,
    s: &LabelStyle,
    buffer: f64,
    origin: [f64; 2],
    width: usize,
    height: usize,
    rgba: &mut [u8],
) -> Result<usize> {
    if rgba.len() != width * height * 4 {
        bail!("invalid label target size");
    }
    if candidates.len() > MAX_CANDIDATES {
        return Err(crate::render_failure::RenderWorkLimit("label_budget","label candidate budget exceeded").into());
    }
    candidates.sort_by(Candidate::order);
    candidates.dedup_by(|a, b| a.order(b).is_eq());
    let tree = RTree::bulk_load(
        candidates
            .iter()
            .enumerate()
            .map(|(index, c)| Entry {
                index,
                bounds: crate::declutter::expanded(c.bounds, buffer / 2.),
            })
            .collect(),
    );
    let view = AABB::from_corners(
        origin,
        [origin[0] + width as f64, origin[1] + height as f64],
    );
    let mut checks = 0usize;
    let mut rendered = 0usize;
    // Only need glyph masks for winning, visible labels. Reuse repeated
    // names within this tile, no permanent unbounded string/bitmap cache.
    let mut masks = BTreeMap::<(String,u32), (Vec<u8>, Vec<u8>)>::new();
    // Same exact style for all visible labels in this pass; reuse its kernel.
    let halo_kernel = HaloKernel::for_style(s);
    let mut curve_cache=CurveMaskCache::default();
    use rstar::Envelope;
    for entry in tree.locate_in_envelope_intersecting(&view) {
        let c = &candidates[entry.index];
        if !c.bounds.intersects(&view) {
            continue;
        }
        // Strict local-max collision rule: any higher-ranked intersecting
        // candidate suppresses this one, even if it is itself suppressed.
        // This is conservative but has no unbounded greedy dependency chain.
        // Adjacent tiles with the padded query make exactly the same decision.
        let mut blocked = false;
        for other in tree.locate_in_envelope_intersecting(&entry.bounds) {
            checks += 1;
            if checks > MAX_COLLISION_CHECKS {
                return Err(crate::render_failure::RenderWorkLimit("collision_budget","label collision budget exceeded").into());
            }
            if other.index < entry.index {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        if let Some(curve)=&c.curve {
            curve.paint(c.layout.size,s,origin,width,height,rgba,&mut curve_cache,halo_kernel.as_ref())?;
            rendered+=1;continue;
        }
        let mask_key=(c.text.clone(),c.layout.size.to_bits());
        if !masks.contains_key(&mask_key) {
            masks.insert(mask_key.clone(), c.layout.masks_with_kernel(s, halo_kernel.as_ref())?);
        }
        let (text, halo) = &masks[&mask_key];
        paint(c, s, origin, width, height, rgba, text, halo);
        rendered += 1;
    }
    Ok(rendered)
}
#[allow(clippy::too_many_arguments)]
fn paint(
    c: &Candidate,
    s: &LabelStyle,
    origin: [f64; 2],
    width: usize,
    height: usize,
    rgba: &mut [u8],
    text: &[u8],
    halo: &[u8],
) {
    let low = c.bounds.lower();
    let high = c.bounds.upper();
    let x0 = (low[0] - origin[0]).floor().clamp(0., width as f64) as usize;
    let x1 = (high[0] - origin[0]).ceil().clamp(0., width as f64) as usize;
    let y0 = (low[1] - origin[1]).floor().clamp(0., height as f64) as usize;
    let y1 = (high[1] - origin[1]).ceil().clamp(0., height as f64) as usize;
    let (sin, cos) = c.angle.sin_cos();
    let w = c.layout.width as usize;
    let h = c.layout.height as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            // Exactly the same world pixel centre on either side of a tile seam.
            let dx = origin[0] + x as f64 + 0.5 - c.anchor[0];
            let dy = origin[1] + y as f64 + 0.5 - c.anchor[1];
            let u = cos * dx + sin * dy + w as f64 / 2. - 0.5;
            let v = -sin * dx + cos * dy + h as f64 / 2. - 0.5;
            let sample = |mask: &[u8]| -> f32 {
                let ix = u.floor() as i32;
                let iy = v.floor() as i32;
                let tx = (u - u.floor()) as f32;
                let ty = (v - v.floor()) as f32;
                let at = |xx: i32, yy: i32| {
                    if xx >= 0 && yy >= 0 && xx < w as i32 && yy < h as i32 {
                        mask[yy as usize * w + xx as usize] as f32 / 255.
                    } else {
                        0.
                    }
                };
                (at(ix, iy) * (1. - tx) + at(ix + 1, iy) * tx) * (1. - ty)
                    + (at(ix, iy + 1) * (1. - tx) + at(ix + 1, iy + 1) * tx) * ty
            };
            let idx = (y * width + x) * 4;
            // A rotated screen-space plate, antialiased at its true edges.
            // It is already part of the layout's collision rectangle.
            if let Some(bg)=&s.background{
                let coverage=((u+0.5).min(w as f64-0.5-u).min(v+0.5).min(h as f64-0.5-v)+0.5).clamp(0.,1.) as f32;
                blend(&mut rgba[idx..idx+4],bg.color,coverage);
            }
            // Both existing render backends output straight RGBA.
            blend(&mut rgba[idx..idx + 4], s.halo, sample(halo));
            blend(&mut rgba[idx..idx + 4], s.color, sample(text));
        }
    }
}
fn blend(dst: &mut [u8], color: [f32; 4], coverage: f32) {
    let a = (color[3] * coverage).clamp(0., 1.);
    if a <= 0. {
        return;
    }
    let da = dst[3] as f32 / 255.;
    let out = a + da * (1. - a);
    let alpha_byte = (out * 255.).round().clamp(0., 255.) as u8;
    if alpha_byte == 0 {
        dst.fill(0);
        return;
    }
    for i in 0..3 {
        dst[i] = ((color[i] * a + dst[i] as f32 / 255. * da * (1. - a)) / out * 255.)
            .round()
            .clamp(0., 255.) as u8;
    }
    dst[3] = alpha_byte;
}

#[cfg(test)]
mod tests {
    // Exact former destination-driven implementation. Kept only in tests,
    // never selected by production and independent from the new kernel.
    fn legacy_halo(text: &[u8], w: usize, h: usize, width: f32) -> Vec<u8> {
        let mut halo = vec![0u8; w * h];
        let radius = width.ceil() as i32;
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let mut a = 0f32;
                for dy in -radius..=radius {
                    for dx in -radius..=radius {
                        let xx = x + dx;
                        let yy = y + dy;
                        if xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                            continue;
                        }
                        let k = (width + 0.5 - (dx as f32).hypot(dy as f32)).clamp(0., 1.);
                        a = a.max(text[yy as usize * w + xx as usize] as f32 * k);
                    }
                }
                halo[y as usize * w + x as usize] = a.round() as u8;
            }
        }
        halo
    }
    #[test]
    fn sparse_halo_matches_exact_reference_for_fractional_widths_and_clipped_masks() {
        let mut rng = 0x879a31cdu32;
        // Arbitrary coverage (including saturated dense masks), single-pixel
        // images, clipped edges, and maximum allowed layout dimensions.
        for (w, h) in [(1usize, 1usize), (2, 7), (17, 9), (384, 64)] {
            for sparse in [false, true] {
                let mut text = vec![0u8; w * h];
                for a in &mut text {
                    rng ^= rng << 13;
                    rng ^= rng >> 17;
                    rng ^= rng << 5;
                    *a = if sparse && rng % 4 != 0 { 0 } else { rng as u8 };
                }
                text[0] = 255;
                text[w*h-1] = 173;
                for width in [0.01, 0.125, 0.5, 0.99, 1., 1.01, 1.5, 2., 2.25, 2.999, 3.] {
                    let k = HaloKernel::new(width);
                    assert_eq!(k.dilate(&text, w, h), legacy_halo(&text, w, h, width),
                        "width={width}, dimensions={w}x{h}, sparse={sparse}");
                }
            }
        }
        let clear = vec![0u8; 31 * 9];
        assert_eq!(HaloKernel::new(1.75).dilate(&clear,31,9), clear);
    }
    #[test]
    fn actual_font_masks_and_halo_match_reference() {
        for face in available_fonts().into_iter().take(6) {
            for width in [0.25, 1., 1.75, 3.] {
                let style = LabelStyle { font_family: face.font_family, font_weight: face.font_weight,
                    font_slant: face.font_slant, size: 15.5, halo_width: width, halo: [1.,1.,1.,1.],
                    ..LabelStyle::default() };
                for text in ["Тула", "улица Металлургов", "р. Упа", "Hill 216.5"] {
                    if let Some(layout) = TextLayout::new(text, &style).unwrap() {
                        let (mask, halo) = layout.masks(&style).unwrap();
                        assert_eq!(halo,legacy_halo(&mask, layout.width as usize, layout.height as usize,width));
                    }
                }
            }
        }
    }
    #[test]
    #[ignore = "release diagnostic: wall time is reported, not asserted"]
    fn halo_reference_benchmark() {
        use std::{hint::black_box, time::Instant};
        let style = LabelStyle { size: 15., halo_width: 2., halo: [1.,1.,1.,1.], ..LabelStyle::default() };
        let names = ["Тула", "Советская улица", "Красноармейский проспект", "улица Ленина",
            "улица Металлургов", "Площадь Победы", "Улица Октябрьская", "Улица Болдина",
            "Центральный парк", "река Упа", "Хлебная площадь", "Городской сквер",
            "Улица Демидовская", "Набережная", "Садовая улица", "Петровский парк"];
        let masks: Vec<_> = names.into_iter().filter_map(|name|TextLayout::new(name,&style).unwrap())
            .map(|layout|{ let (text,_) = layout.masks_with_kernel(&style,None).unwrap();
                (text,layout.width as usize,layout.height as usize) }).collect();
        let k = HaloKernel::new(style.halo_width);
        let old_work:usize=masks.iter().map(|(_,w,h)| {
            (-k.radius..=k.radius).flat_map(|dy|(-k.radius..=k.radius).map(move |dx|(dx,dy)))
                .map(|(dx,dy)|w.saturating_sub(dx.unsigned_abs() as usize)*h.saturating_sub(dy.unsigned_abs() as usize)).sum::<usize>()
        }).sum();
        let new_work:usize=masks.iter().map(|(v,_,_)|v.iter().filter(|a|**a>0).count()*k.taps.len()).sum();
        for (text,w,h) in &masks {
            assert_eq!(legacy_halo(text,*w,*h,style.halo_width),k.dilate(text,*w,*h));
        }
        let mut reference=Vec::new();let mut sparse=Vec::new();
        for i in 0..9 {
            for fast in [i%2==0,i%2!=0] {
                let start=Instant::now();
                for _ in 0..16 {
                    for (text,w,h) in &masks {
                        black_box(if fast {k.dilate(black_box(text),*w,*h)}
                         else {legacy_halo(black_box(text),*w,*h,style.halo_width)});
                    }
                }
                (if fast {&mut sparse} else {&mut reference}).push(start.elapsed().as_secs_f64()*1000.);
            }
        }
        reference.sort_by(f64::total_cmp); sparse.sort_by(f64::total_cmp);
        eprintln!("CPU_HALO_PROFILE masks={} reference_neighbor_samples={} sparse_upper_bound={} reference_p50_ms={:.3} reference_p95_ms={:.3} sparse_p50_ms={:.3} sparse_p95_ms={:.3}",
            masks.len(),old_work,new_work,reference[4],reference[8],sparse[4],sparse[8]);
        assert!(new_work < old_work);
    }

    use super::*;
    #[test]
    fn composed_fields_and_numeric_attributes_are_bounded_and_typed(){
        let style:LabelStyle=serde_json::from_value(serde_json::json!({
          "field":"name","extra_lines":[{"field":"height","field_format":"number","suffix":" m"},
            {"field":"meta","field_format":"boolean","json_path":"open"}],
          "background":{"color":[1.,0.9,0.8,1.],"padding":4.},
          "offset_px":[5.,-7.],"angle_deg":15.,"size_field":"text.size","angle_field":"bearing"
        })).unwrap();
        style.validate().unwrap();
        assert_eq!(style.query_padding(),1024.);
        assert_eq!(style.source_padding(),2048.);
        assert_eq!(LabelStyle::default().source_padding(),768.);
        let props=serde_json::json!({"name":"Город","height":"72.5","meta":"{\"open\":true}","text":{"size":"22"},"bearing":-25.})
            .as_object().unwrap().clone();
        assert_eq!(style.text_for_properties(&props).as_deref(),Some("Город\n72.5 m\ntrue"));
        assert_eq!(style.size_for(&props),22.);
        assert!((style.angle_for(&props)-(-25f64).to_radians()).abs()<1e-10);
        let invalid=serde_json::json!({"name":"Город","height":"nope","bearing":500,"text":{"size":100}})
            .as_object().unwrap().clone();
        assert_eq!(style.text_for_properties(&invalid).as_deref(),Some("Город"));
        assert_eq!(style.size_for(&invalid),style.size);
        assert_eq!(style.angle_for(&invalid),style.angle_deg.to_radians());
        let layout=TextLayout::new_sized("Город\n72.5 m\ntrue",&style,22.).unwrap().unwrap();
        assert!(layout.height>TextLayout::new_sized("Город",&style,22.).unwrap().unwrap().height);
        assert!(layout.masks(&style).unwrap().0.iter().any(|a|*a>0));
        for value in [
           serde_json::json!({"offset_px":[33,0]}),
           serde_json::json!({"angle_deg":181}),
           serde_json::json!({"size_field":"../invalid"}),
           serde_json::json!({"background":{"color":[0,0,0,1],"padding":9}}),
           serde_json::json!({"extra_lines":[{"field":"a"},{"field":"b"},{"field":"c"}]})
        ] {
           assert!(serde_json::from_value::<LabelStyle>(value).unwrap().validate().is_err());
        }
        let legacy=serde_json::to_value(LabelStyle::default()).unwrap();
        for field in ["extra_lines","background","offset_px","angle_deg","size_field","angle_field"]{
           assert!(legacy.get(field).is_none());
        }
    }
    #[test]
    fn horizontal_fractional_anchors_preserve_original_antialiased_glyph_mask() {
        let s = LabelStyle {
            size: 12.,
            color: [0., 0., 0., 1.],
            halo_width: 0.,
            ..LabelStyle::default()
        };
        // Include Cyrillic and both odd and even mask dimensions.
        for value in ["Тула", "Лес", "Гостеевка", "АБ"] {
            let layout = std::sync::Arc::new(TextLayout::new(value, &s).unwrap().unwrap());
            let (mask, halo) = layout.masks(&s).unwrap();
            let c = Candidate::new([67.25, 45.75], 0., value.into(), 1., 1, layout.clone());
            let left = c.anchor[0] - layout.width as f64 / 2.;
            let top = c.anchor[1] - layout.height as f64 / 2.;
            assert_eq!(left.fract(), 0.);
            assert_eq!(top.fract(), 0.);
            let mut rgba = vec![0u8; 160 * 100 * 4];
            paint(&c, &s, [0., 0.], 160, 100, &mut rgba, &mask, &halo);
            for y in 0..layout.height as usize {
                for x in 0..layout.width as usize {
                    let actual = rgba[((top as usize + y) * 160 + left as usize + x) * 4 + 3];
                    assert_eq!(actual, mask[y * layout.width as usize + x], "{value} {x} {y}");
                }
            }
        }
    }
    #[test]
    fn installed_faces_are_real_distinct_and_cyrillic() {
        let faces = available_fonts();
        assert!(faces.contains(&FontFace::default()));
        let regular = font(FontFace::default()).unwrap().rasterize('Ж', 25.);
        let mut distinct = 0;
        for face in faces {
            let f = font(face).unwrap();
            assert!(('А'..='я')
                .chain(['Ё', 'ё'])
                .all(|ch| f.lookup_glyph_index(ch) != 0));
            let (_, pixels) = f.rasterize('Ж', 25.);
            assert!(pixels.iter().any(|a| *a > 0));
            if pixels != regular.1 {
                distinct += 1;
            }
        }
        // Minimal system packages may provide only the default face; Docker ships 16.
        if available_fonts().len() > 1 {
            assert!(distinct > 0);
        }
        assert!(std::ptr::eq(
            font(FontFace::default()).unwrap(),
            font(FontFace::default()).unwrap()
        ));
    }
    #[test]
    fn installed_faces_render_identical_stitched_and_wide_pixels() {
        let origin = [0., 0.];
        let mut tested = 0;
        for face in available_fonts() {
            let s = LabelStyle {
                font_family: face.font_family,
                font_weight: face.font_weight,
                font_slant: face.font_slant,
                ..LabelStyle::default()
            };
            let text = "Северная река";
            let layout = std::sync::Arc::new(TextLayout::new(text, &s).unwrap().unwrap());
            let c = Candidate::new([256., 96.], 0.2, text.into(), 1., 1, layout);
            let mut a = vec![0; 256 * 256 * 4];
            let mut b = a.clone();
            let mut wide = vec![0; 512 * 256 * 4];
            assert_eq!(
                paint_candidates(vec![c.clone()], &s, origin, 256, 256, &mut a).unwrap(),
                1
            );
            assert_eq!(
                paint_candidates(vec![c.clone()], &s, [256., 0.], 256, 256, &mut b).unwrap(),
                1
            );
            assert_eq!(
                paint_candidates(vec![c], &s, origin, 512, 256, &mut wide).unwrap(),
                1
            );
            for i in 0..256 {
                let j = i * 256 * 4;
                let k = i * 512 * 4;
                assert_eq!(&a[j..j + 256 * 4], &wide[k..k + 256 * 4]);
                assert_eq!(&b[j..j + 256 * 4], &wide[k + 256 * 4..k + 512 * 4]);
            }
            assert!(a.chunks_exact(4).any(|p| p[3] > 0) && b.chunks_exact(4).any(|p| p[3] > 0));
            tested += 1;
        }
        eprintln!("verified {tested} installed faces across tile boundaries");
        assert!(tested > 0);
    }
    #[test]
    fn unavailable_face_is_rejected_without_fallback_and_paths_are_not_allowed() {
        for family in FAMILIES {
            for weight in WEIGHTS {
                for slant in SLANTS {
                    let s = LabelStyle {
                        font_family: family,
                        font_weight: weight,
                        font_slant: slant,
                        ..LabelStyle::default()
                    };
                    assert_eq!(s.validate().is_ok(), available_fonts().contains(&s.face()));
                }
            }
        }
        assert!(serde_json::from_value::<LabelStyle>(
            serde_json::json!({"font_family":"../../etc/passwd"})
        )
        .is_err());
        assert!(
            serde_json::from_value::<LabelStyle>(serde_json::json!({"font_weight":"heavy"}))
                .is_err()
        );
        let legacy =
            serde_json::from_value::<LabelStyle>(serde_json::json!({"field":"name"})).unwrap();
        assert_eq!(legacy.face(), FontFace::default());
        assert!(serde_json::to_value(legacy)
            .unwrap()
            .get("font_family")
            .is_none());
    }
    #[test]
    fn real_font_catalog_and_preview_match_renderer_faces() {
        let catalog = font_catalog();
        assert_eq!(catalog.len(), available_fonts().len());
        assert!(!catalog.is_empty() && catalog.len() <= FONT_COUNT);
        let mut distinct = std::collections::BTreeSet::new();
        for entry in catalog {
            assert!(distinct.insert(font_index(entry.face)));
            assert_eq!(entry.scripts, ["Latn", "Cyrl"]);
            assert!(!entry.license.is_empty() && !entry.package.is_empty());
            let rendered = font_preview(entry.face).unwrap();
            assert_eq!(rendered, font_preview(entry.face).unwrap());
            let pixels = image::load_from_memory(&rendered).unwrap().to_rgba8();
            assert_eq!(pixels.dimensions(), (384, 48));
            assert!(pixels.pixels().filter(|p| p[3] > 128).count() > 200);
            assert!(pixels.pixels().any(|p| p[3] == 0));
        }
        let regular = font_preview(FontFace::default()).unwrap();
        let bold = font_preview(FontFace {
            font_weight: FontWeight::Bold,
            ..Default::default()
        })
        .unwrap();
        assert_ne!(regular, bold);
        assert!(serde_json::from_value::<FontFace>(serde_json::json!({
            "font_family":"dejavu_sans","font_weight":"regular","font_slant":"normal","path":"/tmp/f"
        })).is_err());
    }
    #[test]
    fn actual_dejavu_cyrillic_glyphs_not_placeholder() {
        let font = font(FontFace::default()).unwrap();
        for ch in ['Ж', 'Ш', 'щ', 'Я', 'ё', 'м'] {
            assert_ne!(font.lookup_glyph_index(ch), 0);
            let (_, coverage) = font.rasterize(ch, 14.);
            assert!(coverage.iter().any(|a| *a > 0));
        }
        let (_, a) = font.rasterize('Ж', 14.);
        let (_, b) = font.rasterize('Я', 14.);
        assert_ne!(a, b);
        assert!(
            TextLayout::new("Северо-Восточная набережная реки", &LabelStyle::default())
                .unwrap()
                .is_some()
        );
        assert!(TextLayout::new(
            &"Ш".repeat(90),
            &LabelStyle {
                size: 32.,
                halo_width: 3.,
                ..LabelStyle::default()
            }
        )
        .unwrap()
        .is_none());
    }
}
