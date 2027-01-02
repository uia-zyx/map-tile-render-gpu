//! Finite repository-owned civilian style and SVG library. All preview images
//! use exactly the same normalizing PatternStore as uploaded symbols. No request
//! may select an arbitrary file, URL, source, table or global asset namespace.
use super::*;
use map_tile_render_gpu::{
    marker::{MarkerAnchor, PointAssetStyle},
    pattern::PatternStyle,
    project::{ProjectDraft, ProjectNode, ProjectView},
};
use serde_json::{json, Value};
#[path = "builtin_urban_style.rs"]
mod urban_style;
#[path = "builtin_heritage_style.rs"]
mod heritage_style;
#[path = "builtin_historical_catalog.rs"]
mod historical_catalog;
#[path = "builtin_global_topo.rs"]
mod global_topo;
#[path = "builtin_regional_scene.rs"]
mod regional_scene;

pub(super) fn regional_scene_drafts(base:&Shared,source_detail:bool,enable_nature:bool,enable_urban:bool)->Result<Vec<(String,ProjectDraft)>>{regional_scene::drafts(base,source_detail,enable_nature,enable_urban)}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    RussianTopo,
    OsmOverview,
    UsgsCivil,
    EuropeanTopo,
    CityLight,
    CityNight,
    SovietCivil,
    SwissTopo,
    UsTopo,
}
impl Preset {
    pub const LEGACY: [Self; 4] = [
        Self::RussianTopo,
        Self::OsmOverview,
        Self::UsgsCivil,
        Self::EuropeanTopo,
    ];
    pub const ALL: [Self; 9] = [
        Self::RussianTopo,Self::OsmOverview,Self::UsgsCivil,Self::EuropeanTopo,
        Self::CityLight,Self::CityNight,Self::SovietCivil,Self::SwissTopo,Self::UsTopo,
    ];
    pub fn slug(self) -> &'static str {
        match self {
            Self::RussianTopo => "russian-topo",
            Self::OsmOverview => "osm-overview",
            Self::UsgsCivil => "usgs-civil",
            Self::EuropeanTopo => "european-topo",
            Self::CityLight => "city-light",
            Self::CityNight => "city-night",
            Self::SovietCivil => "soviet-civil",
            Self::SwissTopo => "swiss-topo",
            Self::UsTopo => "us-topo",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::RussianTopo => "Русская гражданская топография",
            Self::OsmOverview => "Уличная карта OSM-inspired",
            Self::UsgsCivil => "Американская топография USGS-inspired",
            Self::EuropeanTopo => "Европейская топография",
            Self::CityLight => "Светлая карта",
            Self::CityNight => "Тёмная карта",
            Self::SovietCivil => "Советская топография",
            Self::SwissTopo => "Европейская топография · Швейцарская",
            Self::UsTopo => "Американская топография · USGS",
        }
    }
    fn draft(self) -> Result<ProjectDraft> {
        Ok(serde_json::from_str(match self {
            Self::RussianTopo => include_str!("../../../examples/presets/russian-topo.json"),
            Self::OsmOverview => include_str!("../../../examples/presets/osm-overview.json"),
            Self::UsgsCivil => include_str!("../../../examples/presets/usgs-civil.json"),
            Self::EuropeanTopo => {
                include_str!("../../../examples/presets/european-topo.json")
            }
            Self::CityLight | Self::CityNight | Self::SovietCivil | Self::SwissTopo | Self::UsTopo => bail!("preset requires a matching regional catalogue"),
        })?)
    }
    fn poi(self) -> &'static str {
        match self {
            Self::RussianTopo => "civil-point-russian",
            Self::OsmOverview => "civil-point-osm",
            Self::UsgsCivil => "civil-point-usgs",
            Self::EuropeanTopo => "civil-point-european",
            Self::CityLight | Self::CityNight => "civil-point-osm",
            Self::SovietCivil => "civil-point-russian",
            Self::SwissTopo => "civil-point-european",
            Self::UsTopo => "civil-point-usgs",
        }
    }
}
pub(super) fn bundled_symbols()->&'static [(&'static str,&'static [u8])]{SVG}
const SVG: &[(&str, &[u8])] = &[
    (
        "aquarium",
        include_bytes!("../../../examples/presets/symbols/aquarium.svg"),
    ),
    (
        "attraction",
        include_bytes!("../../../examples/presets/symbols/attraction.svg"),
    ),
    (
        "bridge",
        include_bytes!("../../../examples/presets/symbols/bridge.svg"),
    ),
    (
        "castle",
        include_bytes!("../../../examples/presets/symbols/castle.svg"),
    ),
    (
        "cemetery",
        include_bytes!("../../../examples/presets/symbols/cemetery.svg"),
    ),
    (
        "civil-point-european",
        include_bytes!("../../../examples/presets/symbols/civil-point-european.svg"),
    ),
    (
        "civil-point-osm",
        include_bytes!("../../../examples/presets/symbols/civil-point-osm.svg"),
    ),
    (
        "civil-point-russian",
        include_bytes!("../../../examples/presets/symbols/civil-point-russian.svg"),
    ),
    (
        "civil-point-usgs",
        include_bytes!("../../../examples/presets/symbols/civil-point-usgs.svg"),
    ),
    (
        "crop-rows",
        include_bytes!("../../../examples/presets/symbols/crop-rows.svg"),
    ),
    (
        "deciduous-tree",
        include_bytes!("../../../examples/presets/symbols/deciduous-tree.svg"),
    ),
    (
        "factory",
        include_bytes!("../../../examples/presets/symbols/factory.svg"),
    ),
    (
        "fire-station",
        include_bytes!("../../../examples/presets/symbols/fire-station.svg"),
    ),
    (
        "forest-tree",
        include_bytes!("../../../examples/presets/symbols/forest-tree.svg"),
    ),
    (
        "fountain",
        include_bytes!("../../../examples/presets/symbols/fountain.svg"),
    ),
    (
        "gallery",
        include_bytes!("../../../examples/presets/symbols/gallery.svg"),
    ),
    (
        "harbour",
        include_bytes!("../../../examples/presets/symbols/harbour.svg"),
    ),
    (
        "hospital",
        include_bytes!("../../../examples/presets/symbols/hospital.svg"),
    ),
    (
        "hotel",
        include_bytes!("../../../examples/presets/symbols/hotel.svg"),
    ),
    (
        "library",
        include_bytes!("../../../examples/presets/symbols/library.svg"),
    ),
    (
        "lighthouse",
        include_bytes!("../../../examples/presets/symbols/lighthouse.svg"),
    ),
    (
        "marsh",
        include_bytes!("../../../examples/presets/symbols/marsh.svg"),
    ),
    (
        "meadow",
        include_bytes!("../../../examples/presets/symbols/meadow.svg"),
    ),
    (
        "memorial",
        include_bytes!("../../../examples/presets/symbols/memorial.svg"),
    ),
    (
        "monument",
        include_bytes!("../../../examples/presets/symbols/monument.svg"),
    ),
    (
        "museum",
        include_bytes!("../../../examples/presets/symbols/museum.svg"),
    ),
    (
        "orchard",
        include_bytes!("../../../examples/presets/symbols/orchard.svg"),
    ),
    (
        "park-bench",
        include_bytes!("../../../examples/presets/symbols/park-bench.svg"),
    ),
    (
        "peak",
        include_bytes!("../../../examples/presets/symbols/peak.svg"),
    ),
    (
        "pier",
        include_bytes!("../../../examples/presets/symbols/pier.svg"),
    ),
    (
        "public-service",
        include_bytes!("../../../examples/presets/symbols/public-service.svg"),
    ),
    (
        "quarry",
        include_bytes!("../../../examples/presets/symbols/quarry.svg"),
    ),
    (
        "rail-crossing",
        include_bytes!("../../../examples/presets/symbols/rail-crossing.svg"),
    ),
    (
        "railway-station",
        include_bytes!("../../../examples/presets/symbols/railway-station.svg"),
    ),
    (
        "rocky-ground",
        include_bytes!("../../../examples/presets/symbols/rocky-ground.svg"),
    ),
    (
        "ruins",
        include_bytes!("../../../examples/presets/symbols/ruins.svg"),
    ),
    (
        "sand",
        include_bytes!("../../../examples/presets/symbols/sand.svg"),
    ),
    (
        "school",
        include_bytes!("../../../examples/presets/symbols/school.svg"),
    ),
    (
        "scrub-dots",
        include_bytes!("../../../examples/presets/symbols/scrub-dots.svg"),
    ),
    (
        "settlement",
        include_bytes!("../../../examples/presets/symbols/settlement.svg"),
    ),
    (
        "shelter",
        include_bytes!("../../../examples/presets/symbols/shelter.svg"),
    ),
    (
        "spot-height",
        include_bytes!("../../../examples/presets/symbols/spot-height.svg"),
    ),
    (
        "spring",
        include_bytes!("../../../examples/presets/symbols/spring.svg"),
    ),
    (
        "theatre",
        include_bytes!("../../../examples/presets/symbols/theatre.svg"),
    ),
    (
        "townhall",
        include_bytes!("../../../examples/presets/symbols/townhall.svg"),
    ),
    (
        "tunnel",
        include_bytes!("../../../examples/presets/symbols/tunnel.svg"),
    ),
    (
        "university",
        include_bytes!("../../../examples/presets/symbols/university.svg"),
    ),
    (
        "urban-stipple",
        include_bytes!("../../../examples/presets/symbols/urban-stipple.svg"),
    ),
    (
        "viewpoint",
        include_bytes!("../../../examples/presets/symbols/viewpoint.svg"),
    ),
    (
        "vineyard",
        include_bytes!("../../../examples/presets/symbols/vineyard.svg"),
    ),
    (
        "water-tower",
        include_bytes!("../../../examples/presets/symbols/water-tower.svg"),
    ),
    (
        "water-waves",
        include_bytes!("../../../examples/presets/symbols/water-waves.svg"),
    ),
    (
        "well",
        include_bytes!("../../../examples/presets/symbols/well.svg"),
    ),
    (
        "windmill",
        include_bytes!("../../../examples/presets/symbols/windmill.svg"),
    ),
    (
        "worship",
        include_bytes!("../../../examples/presets/symbols/worship.svg"),
    ),
    (
        "zoo",
        include_bytes!("../../../examples/presets/symbols/zoo.svg"),
    ),
    (
        "bus-stop",
        include_bytes!("../../../examples/presets/symbols/bus-stop.svg"),
    ),
    (
        "dining",
        include_bytes!("../../../examples/presets/symbols/dining.svg"),
    ),
    (
        "cafe",
        include_bytes!("../../../examples/presets/symbols/cafe.svg"),
    ),
    (
        "shop",
        include_bytes!("../../../examples/presets/symbols/shop.svg"),
    ),
    (
        "parking",
        include_bytes!("../../../examples/presets/symbols/parking.svg"),
    ),
    (
        "fuel",
        include_bytes!("../../../examples/presets/symbols/fuel.svg"),
    ),
    (
        "pharmacy",
        include_bytes!("../../../examples/presets/symbols/pharmacy.svg"),
    ),
    (
        "toilets",
        include_bytes!("../../../examples/presets/symbols/toilets.svg"),
    ),
    (
        "information",
        include_bytes!("../../../examples/presets/symbols/information.svg"),
    ),
    (
        "waste",
        include_bytes!("../../../examples/presets/symbols/waste.svg"),
    ),
    (
        "crossing",
        include_bytes!("../../../examples/presets/symbols/crossing.svg"),
    ),
    (
        "entrance",
        include_bytes!("../../../examples/presets/symbols/entrance.svg"),
    ),
    (
        "gate",
        include_bytes!("../../../examples/presets/symbols/gate.svg"),
    ),
    (
        "street-lamp",
        include_bytes!("../../../examples/presets/symbols/street-lamp.svg"),
    ),
    (
        "traffic-signal",
        include_bytes!("../../../examples/presets/symbols/traffic-signal.svg"),
    ),
    (
        "bank",
        include_bytes!("../../../examples/presets/symbols/bank.svg"),
    ),
    (
        "office",
        include_bytes!("../../../examples/presets/symbols/office.svg"),
    ),
    (
        "elevator",
        include_bytes!("../../../examples/presets/symbols/elevator.svg"),
    ),
    (
        "bicycle",
        include_bytes!("../../../examples/presets/symbols/bicycle.svg"),
    ),
    (
        "survey",
        include_bytes!("../../../examples/presets/symbols/survey.svg"),
    ),
    (
        "emergency",
        include_bytes!("../../../examples/presets/symbols/emergency.svg"),
    ),
    (
        "water-drinking",
        include_bytes!("../../../examples/presets/symbols/water-drinking.svg"),
    ),
    (
        "isolated-tree",
        include_bytes!("../../../examples/presets/symbols/isolated-tree.svg"),
    ),
    (
        "power-tower",
        include_bytes!("../../../examples/presets/symbols/power-tower.svg"),
    ),
    (
        "generic-point",
        include_bytes!("../../../examples/presets/symbols/generic-point.svg"),
    ),
    (
        "postal",
        include_bytes!("../../../examples/presets/symbols/postal.svg"),
    ),
    (
        "artwork",
        include_bytes!("../../../examples/presets/symbols/artwork.svg"),
    ),
    (
        "bollard",
        include_bytes!("../../../examples/presets/symbols/bollard.svg"),
    ),
];
#[derive(Deserialize)]
struct Manifest {
    items: Vec<ManifestItem>,
}
#[derive(Deserialize)]
struct ManifestItem {
    id: String,
    title: String,
    kind: String,
    nominal_size_px: f64,
    anchor: String,
}
#[derive(Clone, Serialize)]
struct Entry {
    id: String,
    title: String,
    kind: String,
    nominal_size_px: f64,
    anchor: String,
    asset_id: String,
    width: u32,
    height: u32,
    #[serde(skip)]
    source: &'static [u8],
}
fn entries() -> Result<&'static [Entry]> {
    static ENTRIES: OnceLock<std::result::Result<Vec<Entry>, String>> = OnceLock::new();
    let cached = ENTRIES.get_or_init(|| -> std::result::Result<Vec<Entry>, String> {
        let parse = || -> Result<Vec<Entry>> {
            let manifest: Manifest = serde_json::from_str(include_str!(
                "../../../examples/presets/symbols/manifest.json"
            ))?;
            anyhow::ensure!(
                manifest.items.len() == SVG.len() && SVG.len() <= 96,
                "invalid bundled symbol manifest"
            );
            let mut result = Vec::new();
            let mut ids = std::collections::HashSet::new();
            let mut hashes = std::collections::HashSet::new();
            for i in manifest.items {
                anyhow::ensure!(
                    ids.insert(i.id.clone())
                        && matches!(i.kind.as_str(), "point" | "polygon-pattern")
                        && matches!(i.anchor.as_str(), "center" | "bottom")
                        && (2. ..=128.).contains(&i.nominal_size_px),
                    "invalid bundled symbol metadata"
                );
                let bytes = SVG
                    .iter()
                    .find(|(id, _)| *id == i.id)
                    .context("unknown bundled symbol")?
                    .1;
                let asset_id = PatternStore::trusted_svg_id(bytes)?;
                anyhow::ensure!(
                    hashes.insert(asset_id.clone()),
                    "duplicate packaged symbol pixels"
                );
                result.push(Entry {
                    id: i.id,
                    title: i.title,
                    kind: i.kind,
                    nominal_size_px: i.nominal_size_px,
                    anchor: i.anchor,
                    asset_id,
                    width: 32,
                    height: 32,
                    source: bytes,
                });
            }
            Ok(result)
        };
        parse().map_err(|e| e.to_string())
    });
    cached
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| anyhow::anyhow!("invalid bundled symbol catalog: {e}"))
}
/// Explicit preset instantiation only. Content-addressed imports are idempotent;
/// ordinary projects neither allocate nor gain access to this namespace.
pub fn install(store: &PatternStore) -> Result<()> {
    anyhow::ensure!(
        store.enabled(),
        "built-in preset requires a configured pattern store"
    );
    for e in entries()? {
        // Existing content is re-opened/verified by the scoped store on first
        // use after restart; do not re-rasterize the entire library.
        if store.get(&e.asset_id).is_ok() {
            continue;
        }
        let id = store.import_trusted_svg(e.source)?;
        anyhow::ensure!(
            id == e.asset_id,
            "symbol normalization changed during installation"
        );
    }
    Ok(())
}
/// Existing preset installations used the upload root. The four unchanged
/// style-sign assets form an unambiguous indication that this scope already
/// opted into the public bundled library. New installations have a separately
/// bounded trusted namespace. Ordinary scopes are not automatically populated.
fn already_installed(store: &PatternStore) -> Result<bool> {
    if store.has_trusted_library()? {
        return Ok(true);
    }
    for id in [
        "civil-point-russian",
        "civil-point-osm",
        "civil-point-usgs",
        "civil-point-european",
    ] {
        if store.get(&entry(id)?.asset_id).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}
/// Enumerate only actual assets in this scope. Refresh an existing explicitly
/// installed library with immutable server-owned content, retaining old PNGs and
/// references. No ordinary-project allocation, arbitrary file or cross-scope ID.
pub fn list(store: &PatternStore) -> Result<Value> {
    if !store.enabled() {
        return Ok(json!({"symbols":[]}));
    }
    if already_installed(store)? {
        install(store)?;
    }
    let mut present = Vec::new();
    for e in entries()? {
        if let Ok(a) = store.get(&e.asset_id) {
            let mut e = e.clone();
            e.width = a.pixels.width();
            e.height = a.pixels.height();
            present.push(e);
        }
    }
    Ok(json!({"symbols":present}))
}
fn entry(id: &str) -> Result<&'static Entry> {
    entries()?
        .iter()
        .find(|x| x.id == id)
        .context("unknown bundled symbol")
}
pub fn style(preset: Preset, id: &str, style: &mut Style) -> Result<()> {
    if matches!(id.strip_prefix("overview-").unwrap_or(id),"railways"|"paths"){style.line_grade=true;}
    if urban_style::urban(preset){return urban_style::paint(preset,id,style);}
    if preset==Preset::SovietCivil{return heritage_style::paint(id,style);}
    if global_topo::global_topo(preset){return global_topo::paint(preset,id,style);}
    use labels::{FontFamily, FontSlant, FontWeight};
    if let Some(label) = style.label.as_mut() {
        label.font_family = match preset {
            Preset::RussianTopo
                if matches!(
                    id,
                    "places" | "streams" | "water" | "heights" | "index-contours"
                ) =>
            {
                FontFamily::LiberationSerif
            }
            Preset::RussianTopo => FontFamily::LiberationSans,
            Preset::OsmOverview => FontFamily::DejaVuSans,
            Preset::UsgsCivil => FontFamily::LiberationSans,
            Preset::EuropeanTopo => FontFamily::LiberationSerif,
            Preset::CityLight | Preset::CityNight | Preset::SovietCivil | Preset::SwissTopo | Preset::UsTopo => unreachable!("specialized paint selected above"),
        };
        label.font_weight = if id == "places"
            || (preset == Preset::RussianTopo && matches!(label.font_family, FontFamily::LiberationSans))
        {
            FontWeight::Bold
        } else {
            FontWeight::Regular
        };
        label.font_slant = if matches!(id, "streams" | "water" | "heights" | "index-contours")
            && preset != Preset::OsmOverview
        {
            FontSlant::Italic
        } else {
            FontSlant::Normal
        };
    }
    let symbol = match id {
        "poi" | "local-poi" | "detail-points" | "trees" => {
            style.civil_symbols = true;
            style.civil_symbols_monochrome = preset == Preset::RussianTopo;
            style.civil_symbols_fallback = id != "trees";
            style.civil_symbols_historical = false;
            style.point_asset = None;
            None
        }
        "heights" | "places" if preset == Preset::RussianTopo => {
            style.point = [0.08, 0.08, 0.08, 1.];
            style.point_asset = None;
            None
        }
        "heights" => Some("spot-height"),
        "places" => Some("settlement"),
        _ => None,
    };
    if let Some(symbol) = symbol {
        let e = entry(symbol)?;
        style.point_asset = Some(PointAssetStyle {
            asset_id: e.asset_id.clone(),
            size: e.nominal_size_px,
            anchor: if e.anchor == "bottom" {
                MarkerAnchor::Bottom
            } else {
                MarkerAnchor::Center
            },
            ..Default::default()
        });
    }
    if id == "forest" && preset != Preset::OsmOverview {
        let e = entry(if preset == Preset::EuropeanTopo {
            "deciduous-tree"
        } else {
            "forest-tree"
        })?;
        style.hatch = None;
        style.pattern = Some(PatternStyle {
            asset_id: e.asset_id.clone(),
            size: e.nominal_size_px,
            gap: 9.,
            angle: 0.,
            opacity: 0.68,
        });
    }
    style.validate()
}
/// Only the repository-owned road/stream leaves get the new default.
fn stock_curve_limit(id:&str)->Option<f64>{
    match id.strip_prefix("overview-").unwrap_or(id){
        "major-roads"|"secondary-roads"|"minor-roads"=>Some(35.),
        "streams"=>Some(45.),
        _=>None,
    }
}
fn enable_stock_curves(nodes:&mut [ProjectNode]){
    use labels::{LineLabelLayout,Placement};
    for n in nodes{
        match n{
            ProjectNode::Group{children,..}=>enable_stock_curves(children),
            ProjectNode::Layer{id,source_id,style_ref,style,..} if id==source_id&&style_ref.is_none()=>{
                let Some(limit)=stock_curve_limit(id)else{continue;};
                if let Some(l)=style.label.as_mut(){
                    // A custom background/rotation/multiline label remains
                    // legal and untouched rather than being silently reset.
                    if l.placement==Placement::Line&&l.line_layout==LineLabelLayout::Tangent
                        &&l.extra_lines.is_empty()&&l.background.is_none()&&l.angle_deg==0.&&l.angle_field.is_none(){
                        l.line_layout=LineLabelLayout::FollowCurve;l.max_turn_deg=Some(limit);
                    }
                }
            }
            _=>{}
        }
    }
}
// Style compatibility is a property of the registered physical schema, not
// an authorization policy. Keep the existing named contracts; also recognize
// a copied regional generation under another explicitly authorized alias.
// Never use this helper for cache lifetime, connection selection, or grants.
fn osm_style_profile(source: &str, schema: &str, table: &str, geom: &str) -> Option<&'static str> {
    if geom != "way" || !matches!(table, "planet_osm_polygon" | "planet_osm_line" | "planet_osm_point") {
        return None;
    }
    match source {
        "regional" => Some("regional"),
        "classic-osm" => Some("classic-osm"),
        _ if schema.strip_prefix("map_region_").is_some_and(|generation|
            generation.len() == 16 && generation.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')))
            => Some("regional"),
        _ => None,
    }
}
fn osm_binding_profile(binding: &map_tile_render_gpu::catalog::LeafBinding) -> Option<&'static str> {
    osm_style_profile(binding.source_id(), &binding.table.schema, &binding.table.table, &binding.table.geometry_column)
}
fn regional_draft(preset: Preset, base: &Shared, title: String) -> Result<ProjectDraft> {
    if urban_style::urban(preset) || preset==Preset::SovietCivil || global_topo::global_topo(preset) {
        let heritage=preset==Preset::SovietCivil;
        let global=global_topo::global_topo(preset);
        // A palette can only provide opaque neutral backgrounds where the
        // existing operator catalogue supplies both native paper partitions.
        for (alias,lo,hi) in [("paper-color",0u8,9u8),("paper-background",10u8,22u8)] {
            let layer=&base.layers[*base.ids.get(alias).context("neutral map preset needs both paper layers")?].cfg;
            anyhow::ensure!(!matches!(layer.kind,Kind::Raster|Kind::Hillshade) && layer.min_zoom<=lo && layer.max_zoom>=hi,
                "neutral map preset requires the native regional paper zoom partitions");
        }
        let mut draft=super::live_projects::config_from_base(base,title);
        for node in &mut draft.nodes {
            let ProjectNode::Layer{id,style,visible,opacity,filter,hillshade,..}=node else {continue;};
            if heritage {
                if let Some(binding)=base.ids.get(id).and_then(|i|base.layers[*i].catalog_leaf.as_ref()) {
                    if osm_binding_profile(binding)==Some("regional") && binding.table.table=="planet_osm_point" {
                        if let Some(extra)=heritage_style::detail_symbol_filter(id) {
                            *filter=Some(if let Some(old)=filter.take(){map_tile_render_gpu::catalog::FilterExpr::And{children:vec![old,extra]}}else{extra});
                        }
                    }
                }
            }
            *visible=if heritage{heritage_style::visibility(id,*visible)}else if global{global_topo::visibility(preset,id,*visible)}else{urban_style::visibility(id,*visible)};
            let canonical=id.strip_prefix("overview-").unwrap_or(id);
            if matches!(canonical,"paper-color"|"paper-background"|"landuse"|"rural-settlement"|"green"|"forest"|"water"|"major-roads"|"secondary-roads"|"minor-roads"|"places"|"buildings"){*opacity=1.;}
            if matches!(canonical,"admin-boundaries"){*opacity=0.65;}
            if global&&preset==Preset::SwissTopo&&matches!(canonical,"hillshade"|"hillshade-light") {
                if matches!(base.layers[*base.ids.get(id).context("unknown configured layer")?].cfg.kind,Kind::Hillshade){
                    use map_tile_render_gpu::hillshade::{HillshadeMode,HillshadeBlend};
                    *opacity=if canonical=="hillshade-light"{0.35}else{0.20};
                    let mut settings=hillshade.clone().unwrap_or_default();
                    settings.mode=HillshadeMode::Regular;settings.azimuth=Some(315.);settings.altitude=Some(45.);
                    settings.blend=HillshadeBlend::Overlay;
                    settings.validate()?;
                    *hillshade=Some(settings);
                }
            }
            if !matches!(base.layers[*base.ids.get(id).context("unknown configured layer")?].cfg.kind,Kind::Raster|Kind::Hillshade) {
                if matches!(id.strip_prefix("overview-").unwrap_or(id),"railways"|"paths"){style.line_grade=true;}
                if heritage{heritage_style::paint(id,style)?;}else if global{
                    global_topo::paint(preset,id,style)?;
                    // Project creation first validates the primitive draft
                    // with no project symbol store. The trusted bundled
                    // pattern is assigned by apply_draft after install.
                    style.pattern=None;
                }else{urban_style::paint(preset,id,style)?;}
            }
        }
        if heritage || global {
            // Only recognized configured water bindings can receive an extra
            // hatch leaf. The ordinary water source is untouched and the
            // overlay is constrained by its original filter plus actual tag.
            let profile=if heritage{Some(historical_catalog::load()?)}else{None};
            let mut nodes=Vec::with_capacity(draft.nodes.len()+7);
            for mut node in draft.nodes.drain(..) {
                // The classification fields are known only for the two
                // supported OSM catalogue contracts; arbitrary sources keep
                // their existing fields and filters.
                let binding=if let ProjectNode::Layer{id,..}=&node {
                    base.ids.get(id).and_then(|i|base.layers[*i].catalog_leaf.as_ref())
                }else{None};
                let mut places=Vec::new();
                let mut surfaces=Vec::new();
                if let Some((profile,(b, contract)))=profile.as_ref().zip(binding.and_then(|b|osm_binding_profile(b).map(|contract|(b,contract)))) {
                    if matches!(b.table.table.as_str(),"planet_osm_line"|"planet_osm_polygon") {
                        heritage_style::hydrography(&mut node,contract)?;
                        surfaces=profile.apply(&mut node,contract,&b.table.table)?;
                    }else if b.table.table=="planet_osm_point" {
                        places=heritage_style::place_partition(&mut node,contract)?;
                    }
                }
                let overlay=if let ProjectNode::Layer{id,..}=&node {
                    if matches!(id.as_str(),"water"|"overview-water"){
                        base.ids.get(id).and_then(|i|base.layers[*i].catalog_leaf.as_ref()).and_then(|b|{
                            if b.table.table!="planet_osm_polygon" {return None;}
                            match osm_binding_profile(b){Some("regional")=>Some("category"),Some("classic-osm")=>Some("natural"),_=>None}
                        }).map(|column|if heritage{heritage_style::wetland_overlay(&node,column)}else{global_topo::wetland_overlay(preset,&node,column)}).transpose()?
                    }else{None}
                }else{None};
                // Composite priority follows persisted paint order: small
                // localities first, towns/villages next, major settlements last.
                nodes.extend(places.into_iter().rev());
                nodes.push(node);
                if let Some(overlay)=overlay{nodes.push(overlay);}
                nodes.extend(surfaces);
            }
            draft.nodes=nodes;
        }
        enable_stock_curves(&mut draft.nodes);
        draft.validate()?;
        return Ok(draft);
    }

    fn collect(nodes: &[ProjectNode], out: &mut HashMap<String, ProjectNode>) {
        for node in nodes {
            match node {
                ProjectNode::Group { children, .. } => collect(children, out),
                ProjectNode::Layer { id, .. } => { out.insert(id.clone(), node.clone()); }
            }
        }
    }
    let mut palette = HashMap::new();
    collect(&preset.draft()?.nodes, &mut palette);
    let mut draft = super::live_projects::config_from_base(base, title);
    for node in &mut draft.nodes {
        let ProjectNode::Layer { id, style: current, visible, opacity, hillshade, .. } = node else {
            continue;
        };
        let canonical = id.strip_prefix("overview-").unwrap_or(id);
        let canonical = if canonical == "mid-buildings" { "buildings" } else { canonical };
        if let Some(ProjectNode::Layer { style: look, visible: show, opacity: alpha, hillshade: shade, .. }) = palette.get(canonical) {
            let kind = base.layers[*base.ids.get(id).context("unknown configured layer")?].cfg.kind;
            if matches!(kind, Kind::Raster | Kind::Hillshade) {
                if preset != Preset::RussianTopo { *visible = *show; *opacity = *alpha; }
                if shade.is_some() { *hillshade = shade.clone(); }
            } else if preset != Preset::RussianTopo {
                // Inherit only cartographic appearance. Regional partitions,
                // feature-specific visibility, class fills and aggregation are
                // already derived from the operator's source and must survive.
                current.fill = look.fill;
                current.stroke = look.stroke;
                current.point = look.point;
                current.radius = look.radius;
                current.width = look.width;
                current.casing = look.casing.clone();
                current.dash = look.dash;
                current.hatch = look.hatch.clone();
                if let (Some(label), Some(prototype)) = (current.label.as_mut(), look.label.as_ref()) {
                    label.color = prototype.color;
                    label.halo = prototype.halo;
                    label.halo_width = prototype.halo_width;
                    label.size = prototype.size;
                }
            }
        }
        // Retain original regional style for Russian maps, but register the
        // reusable library through apply_draft below on activation.
        if preset == Preset::OsmOverview && matches!(canonical, "relief" | "hillshade" | "hillshade-light" | "contours" | "index-contours" | "heights") {
            *visible = false;
        }
    }
    enable_stock_curves(&mut draft.nodes);
    draft.validate()?;
    Ok(draft)
}

/// A project preset may only select exact existing configured source aliases.
/// Source paths, database tables and original configured zoom limits remain
/// unchanged. Narrowed base aliases can only narrow the preset further.
pub(super) fn project_draft(preset: Preset, base: &Shared, title: String) -> Result<ProjectDraft> {
    // Direct regional configurations retain logical overview/detail styles
    // without an obsolete materialized mid-buildings source. Recognize the
    // exact three configured catalogue bindings; preserve compatibility for
    // already-active historical regional configs without generating them.
    let binding_at = |id: &str| base.ids.get(id)
        .and_then(|index| base.layers.get(*index))
        .and_then(|layer| layer.catalog_leaf.as_ref());
    let direct = binding_at("buildings").is_some_and(|scope| {
        let contract = osm_binding_profile(scope);
        contract.is_some() && [
            ("buildings", "planet_osm_polygon"),
            ("overview-major-roads", "planet_osm_line"),
            ("overview-places", "planet_osm_point"),
        ].into_iter().all(|(id, table)| {
            binding_at(id).is_some_and(|binding| {
                binding.table.table == table
                    && binding.source_id() == scope.source_id()
                    && binding.table.schema == scope.table.schema
                    && osm_binding_profile(binding) == contract
            })
        })
    });
    if base.ids.contains_key("paper-color") && base.ids.contains_key("overview-major-roads")
        && (direct || base.ids.contains_key("mid-buildings")) {
        return regional_draft(preset, base, title);
    }
    let mut draft = preset.draft()?;
    // The white-paper, gentle-DEM and rural-settlement aliases are only present
    // in the Russian example draft. The other three styles remain unchanged.
    let omitted = if preset == Preset::RussianTopo {
        0
    } else {
        ["paper-background", "hillshade-light", "rural-settlement"]
            .into_iter()
            .filter(|id| base.ids.contains_key(*id))
            .count()
    };
    anyhow::ensure!(
        draft.sources.len() == base.layers.len() - omitted,
        "civil preset requires a matching configured catalogue"
    );
    for src in &draft.sources {
        match src {
            map_tile_render_gpu::project::ProjectSource::Configured { id, layer_id }
                if id == layer_id && base.ids.contains_key(layer_id) => {}
            _ => bail!("civil preset configured catalog mismatch"),
        }
    }
    fn visit(nodes: &mut [ProjectNode], base: &Shared) -> Result<()> {
        for n in nodes {
            match n {
                ProjectNode::Group { children, .. } => visit(children, base)?,
                ProjectNode::Layer {
                    id,
                    source_id,
                    style,
                    min_zoom,
                    max_zoom,
                    ..
                } => {
                    anyhow::ensure!(id == source_id, "invalid bundled preset source");
                    let cfg =
                        &base.layers[*base.ids.get(id).context("unknown configured layer")?].cfg;
                    *min_zoom = (*min_zoom).max(cfg.min_zoom);
                    *max_zoom = (*max_zoom).min(cfg.max_zoom);
                    anyhow::ensure!(
                        *min_zoom <= *max_zoom,
                        "preset has no common configured zoom range"
                    );
                    if matches!(cfg.kind, Kind::Raster | Kind::Hillshade) {
                        *style = cfg.style.clone();
                        style.pattern = None;
                        style.point_asset = None;
                        style.civil_symbols = false;
                        style.civil_symbols_historical = false;
                    } else {
                        if style.feature_zoom.is_none() {
                            style.feature_zoom = cfg.style.feature_zoom.clone();
                        }
                        if style.generalization.is_none() {
                            style.generalization = cfg.style.generalization.clone();
                        }
                        if style.building_aggregation.is_none() {
                            style.building_aggregation = cfg.style.building_aggregation.clone();
                        }
                        if style.point_declutter.is_none() {
                            style.point_declutter = cfg.style.point_declutter.clone();
                        }
                        if let Some(label) = style.label.as_mut() {
                            label.min_zoom = label.min_zoom.max(*min_zoom);
                            label.max_zoom = label.max_zoom.min(*max_zoom);
                            if label.priority_field.is_none() {
                                label.priority_field = cfg
                                    .style
                                    .label
                                    .as_ref()
                                    .and_then(|l| l.priority_field.clone());
                            }
                            if label.min_zoom > label.max_zoom {
                                style.label = None;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
    visit(&mut draft.nodes, base)?;
    draft.title = title;
    draft.view = base.view.map(|v| ProjectView {
        lon: v.lon,
        lat: v.lat,
        zoom: v.zoom,
    });
    draft.validate()?;
    Ok(draft)
}
pub(super) fn apply_draft(preset: Preset, draft: &mut ProjectDraft, base: &Shared) -> Result<()> {
    // These regional drafts are fully painted during project_draft, including
    // source-aware field mappings, class partitions and the optional wetland
    // overlay. The later asset-install phase must not erase that materialized
    // paint by rerunning the generic reset. None requires deferred SVG paint.
    if urban_style::urban(preset) || preset==Preset::SovietCivil {return draft.validate();}
    fn visit(preset: Preset, nodes: &mut [ProjectNode], base: &Shared) -> Result<()> {
        for n in nodes {
            match n {
                ProjectNode::Group { children, .. } => visit(preset, children, base)?,
                ProjectNode::Layer { id, source_id, style: s, style_ref, .. } => {
                    if preset==Preset::SovietCivil && historical_catalog::surface_alias(id,source_id) {
                        anyhow::ensure!(base.ids.contains_key(source_id)&&style_ref.is_none(),"unexpected historical surface alias");
                        s.validate()?;
                        continue;
                    }
                    if preset==Preset::SovietCivil && matches!(id.as_str(),"preset-places-villages"|"preset-places-localities") {
                        anyhow::ensure!(source_id=="places"&&base.ids.contains_key(source_id)&&style_ref.is_none(),"unexpected preset place alias");
                        s.validate()?;
                        continue;
                    }
                    if (preset==Preset::SovietCivil || global_topo::global_topo(preset)) && matches!(id.as_str(),"preset-wetland-water"|"preset-wetland-overview-water") {
                        anyhow::ensure!(id.strip_prefix("preset-wetland-")==Some(source_id.as_str())
                            && matches!(source_id.as_str(),"water"|"overview-water")
                            && base.ids.contains_key(source_id) && style_ref.is_none(),"unexpected preset wetland alias");
                        s.validate()?;
                        continue;
                    }
                    // Presets change only independent styles. Shared style
                    // definitions and their materialized leaves are user-owned.
                    if style_ref.is_some() {continue;}
                    let k = base.layers[*base.ids.get(id).context("unknown configured layer")?]
                        .cfg
                        .kind;
                    if !matches!(k, Kind::Raster | Kind::Hillshade) {
                        style(preset, id, s)?;
                    }
                }
            }
        }
        Ok(())
    }
    visit(preset, &mut draft.nodes, base)?;
    enable_stock_curves(&mut draft.nodes);
    draft.validate()
}
/// Upgrade only changed default label fields of an existing automatically
/// seeded project; all other paint, filters, source aliases and linked styles
/// remain user-owned. Use fully materialized current stock label as the oracle
/// after removing only the new curve controls.
pub(super) fn upgrade_stock_curve_labels(existing:&mut ProjectDraft,stock:&ProjectDraft)->Result<bool>{
    use labels::{LabelStyle,LineLabelLayout};
    fn collect(nodes:&[ProjectNode],out:&mut HashMap<String,LabelStyle>){
        for n in nodes{match n{
            ProjectNode::Group{children,..}=>collect(children,out),
            ProjectNode::Layer{id,source_id,style_ref,style,..} if id==source_id&&style_ref.is_none()&&stock_curve_limit(id).is_some()=>{
                if let Some(l)=style.label.as_ref().filter(|l|l.line_layout==LineLabelLayout::FollowCurve){out.insert(id.clone(),l.clone());}
            }
            _=>{}
        }}
    }
    fn visit(nodes:&mut [ProjectNode],stock:&HashMap<String,LabelStyle>)->Result<bool>{
        let mut changed=false;
        for n in nodes{match n{
            ProjectNode::Group{children,..}=>changed|=visit(children,stock)?,
            ProjectNode::Layer{id,source_id,style_ref,style,..} if id==source_id&&style_ref.is_none()=>{
                let Some(new)=stock.get(id)else{continue;};
                let Some(label)=style.label.as_mut()else{continue;};
                let mut old=new.clone();old.line_layout=LineLabelLayout::Tangent;old.max_turn_deg=None;
                if serde_json::to_value(&*label)?==serde_json::to_value(&old)?{
                    label.line_layout=new.line_layout;label.max_turn_deg=new.max_turn_deg;changed=true;
                }
            }
            _=>{}
        }}
        Ok(changed)
    }
    let mut labels=HashMap::new();collect(&stock.nodes,&mut labels);
    labels.retain(|id,_| existing.sources.iter().any(|source|
        matches!(source,map_tile_render_gpu::project::ProjectSource::Configured{id:alias,layer_id} if alias==id&&layer_id==id)));
    visit(&mut existing.nodes,&labels)
}
/// Upgrade only the unchanged stroke of an existing automatically seeded Russian
/// project. A modified stroke or an explicit mask is user-owned and left alone.
pub(super) fn upgrade_russian_road_masks(draft: &mut ProjectDraft) -> Result<bool> {
    fn has_configured(nodes: &[ProjectNode], id: &str) -> bool {
        nodes.iter().any(|n| match n {
            ProjectNode::Group { children, .. } => has_configured(children, id),
            ProjectNode::Layer {
                id: node,
                source_id,
                ..
            } => node == id && source_id == id,
        })
    }
    for id in ["landuse", "buildings"] {
        if !has_configured(&draft.nodes,id) ||
            !draft.sources.iter().any(|s|matches!(s,map_tile_render_gpu::project::ProjectSource::Configured{id:alias,layer_id} if alias==id&&layer_id==id)) {
            return Ok(false);
        }
    }
    fn visit(nodes: &mut [ProjectNode], replacements: &HashMap<String, Style>) -> bool {
        let mut changed = false;
        for node in nodes {
            match node {
                ProjectNode::Group { children, .. } => changed |= visit(children, replacements),
                ProjectNode::Layer {
                    id,
                    source_id,
                    style,
                    style_ref,
                    ..
                } if id == source_id && style_ref.is_none() => {
                    let old = match id.as_str() {
                        "minor-roads" => [1., 0.9686, 0.9059, 1.],
                        "secondary-roads" => [0.949, 0.7176, 0.498, 1.],
                        "major-roads" => [0.9725, 0.5843, 0.2784, 1.],
                        _ => continue,
                    };
                    if style.stroke == old
                        && style.spatial_mask.is_none()
                        && style.pattern.is_none()
                    {
                        if let Some(new) = replacements.get(id) {
                            style.stroke = new.stroke;
                            style.spatial_mask = new.spatial_mask.clone();
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        changed
    }
    fn collect(nodes: &[ProjectNode], out: &mut HashMap<String, Style>) {
        for node in nodes {
            match node {
                ProjectNode::Group { children, .. } => collect(children, out),
                ProjectNode::Layer { id, style, .. } if style.spatial_mask.is_some() => {
                    out.insert(id.clone(), style.clone());
                }
                _ => {}
            }
        }
    }
    let mut replacements = HashMap::new();
    collect(&Preset::RussianTopo.draft()?.nodes, &mut replacements);
    replacements.retain(|id, _| draft.sources.iter().any(|source|
        matches!(source, map_tile_render_gpu::project::ProjectSource::Configured { id: alias, layer_id }
            if alias == id && layer_id == id)));
    Ok(visit(&mut draft.nodes, &replacements))
}

pub(super) fn available(base: &Shared) -> Value {
    json!(Preset::ALL
        .into_iter()
        .filter(|p| project_draft(*p, base, "Preset".into()).is_ok())
        .map(|p| json!({"id":p,"title":p.title()}))
        .collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_style_alias_does_not_change_physical_contract() {
        for table in ["planet_osm_point", "planet_osm_line", "planet_osm_polygon"] {
            assert_eq!(osm_style_profile("regional-oracle", "map_region_0123456789abcdef", table, "way"), Some("regional"));
            assert_eq!(osm_style_profile("operator-catalog", "map_region_0123456789abcdef", table, "way"), Some("regional"));
            assert_eq!(osm_style_profile("regional", "map_region", table, "way"), Some("regional"));
            assert_eq!(osm_style_profile("classic-osm", "classic_fixture", table, "way"), Some("classic-osm"));
            assert_eq!(osm_style_profile("operator-catalog", "unrelated", table, "way"), None);
            assert_eq!(osm_style_profile("operator-catalog", "map_region_0123456789ABCDEF", table, "way"), None);
            assert_eq!(osm_style_profile("operator-catalog", "map_region_0123456789abcdef", table, "shape"), None);
        }
        assert_eq!(osm_style_profile("operator-catalog", "map_region_0123456789abcdef", "private_table", "way"), None);
    }
    #[test]
    fn russian_mask_migration_preserves_user_colors_and_is_idempotent() -> Result<()> {
        fn roads(nodes: &mut [ProjectNode], f: &mut impl FnMut(&str, &mut Style)) {
            for node in nodes {
                match node {
                    ProjectNode::Group { children, .. } => roads(children, f),
                    ProjectNode::Layer { id, style, .. } => f(id, style),
                }
            }
        }
        let mut draft = Preset::RussianTopo.draft()?;
        let custom = [0.2, 0.3, 0.4, 1.0];
        roads(&mut draft.nodes, &mut |id, style| {
            style.stroke = match id {
                "minor-roads" => [1., 0.9686, 0.9059, 1.],
                "major-roads" => [0.9725, 0.5843, 0.2784, 1.],
                "secondary-roads" => custom,
                _ => return,
            };
            style.spatial_mask = None;
        });
        assert!(upgrade_russian_road_masks(&mut draft)?);
        roads(&mut draft.nodes, &mut |id, style| match id {
            "minor-roads" | "major-roads" => {
                assert_eq!(
                    style.spatial_mask.as_ref().unwrap().inside_stroke,
                    Some([1.; 4])
                );
            }
            "secondary-roads" => {
                assert_eq!(style.stroke, custom);
                assert!(style.spatial_mask.is_none());
            }
            _ => {}
        });
        assert!(!upgrade_russian_road_masks(&mut draft)?);
        Ok(())
    }
    #[test]
    fn russian_mask_migration_never_changes_a_linked_snapshot() -> Result<()> {
        fn link(nodes:&mut [ProjectNode]) -> Option<Style> {
            for node in nodes {
                match node {
                    ProjectNode::Group{children,..}=>{
                        if let Some(style)=link(children){return Some(style);}
                    }
                    ProjectNode::Layer{id,style,style_ref,..} if id=="minor-roads"=>{
                        style.stroke=[1.,0.9686,0.9059,1.];
                        style.spatial_mask=None;
                        *style_ref=Some("shared-road".into());
                        return Some(style.clone());
                    }
                    _=>{}
                }
            }
            None
        }
        let mut draft=Preset::RussianTopo.draft()?;
        let original=link(&mut draft.nodes).context("missing linked road fixture")?;
        draft.style_library.push(map_tile_render_gpu::project::LinkedStyle{
            id:"shared-road".into(),title:"Shared road".into(),style:original.clone()
        });
        draft.validate()?;
        let _=upgrade_russian_road_masks(&mut draft)?;
        // A migration that changed even one linked leaf would fail the
        // canonical-snapshot validator, not silently rewrite the library.
        draft.validate()?;
        assert_eq!(serde_json::to_value(&draft.style_library[0].style)?,serde_json::to_value(original)?);
        Ok(())
    }

    #[test]
    fn legacy_full_upload_root_can_refresh_library_without_hash_rewrite() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source_root = root.path().join("source");
        let source = PatternStore::at(&source_root)?;
        install(&source)?;
        let legacy_root = root.path().join("old-preset");
        let legacy = PatternStore::at(&legacy_root)?;
        for id in [
            "civil-point-russian",
            "civil-point-osm",
            "civil-point-usgs",
            "civil-point-european",
        ] {
            let hash = &entry(id)?.asset_id;
            std::fs::copy(
                source_root
                    .join(".trusted-builtins")
                    .join(format!("{hash}.png")),
                legacy_root.join(format!("{hash}.png")),
            )?;
        }
        // An older, user-referenced symbol must stay accessible even when
        // new automatic signs have different content IDs.
        let old = source.import_trusted_svg(br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="7" fill="#123456"/></svg>"##)?;
        let old_path = legacy_root.join(format!("{old}.png"));
        std::fs::copy(
            source_root
                .join(".trusted-builtins")
                .join(format!("{old}.png")),
            &old_path,
        )?;
        let old_pixels = legacy.get(&old)?.pixels.clone();
        let old_bytes = std::fs::read(&old_path)?;
        for i in 0..123 {
            std::fs::write(legacy_root.join(format!("legacy-file-{i}")), b"retained")?;
        }
        assert_eq!(std::fs::read_dir(&legacy_root)?.count(), 128);
        assert_eq!(
            list(&legacy)?["symbols"].as_array().unwrap().len(),
            SVG.len()
        );
        assert!(legacy.get(&entry("hospital")?.asset_id).is_ok());
        assert_eq!(legacy.get(&old)?.pixels, old_pixels);
        assert_eq!(std::fs::read(&old_path)?, old_bytes);
        let restarted = PatternStore::at(&legacy_root)?;
        assert_eq!(
            list(&restarted)?["symbols"].as_array().unwrap().len(),
            SVG.len()
        );
        assert_eq!(restarted.get(&old)?.pixels, old_pixels);
        let ordinary = PatternStore::at(&root.path().join("ordinary"))?;
        assert!(list(&ordinary)?["symbols"].as_array().unwrap().is_empty());
        assert!(ordinary.get(&entry("hospital")?.asset_id).is_err());
        Ok(())
    }
    #[test]
    fn scoped_library_normalized_restart_and_defaults() -> Result<()> {
        let root = tempfile::tempdir()?;
        let a = PatternStore::at(&root.path().join("a"))?;
        let b = PatternStore::at(&root.path().join("b"))?;
        assert_eq!(list(&a)?["symbols"].as_array().unwrap().len(), 0);
        install(&a)?;
        install(&a)?;
        assert_eq!(list(&a)?["symbols"].as_array().unwrap().len(), SVG.len());
        assert!(list(&b)?["symbols"].as_array().unwrap().is_empty());
        let restarted = PatternStore::at(&root.path().join("a"))?;
        assert_eq!(list(&a)?, list(&restarted)?);
        for p in Preset::LEGACY {
            let mut s = Style::default();
            style(p, "poi", &mut s)?;
            assert!(s.civil_symbols && s.point_asset.is_none());
            assert_eq!(s.civil_symbols_monochrome, p == Preset::RussianTopo);
        }
        let mut forest = Style::default();
        style(Preset::RussianTopo, "forest", &mut forest)?;
        assert!(a.get(&forest.pattern.unwrap().asset_id).is_ok());
        Ok(())
    }
}
