use map_tile_render_gpu::labels::{available_fonts,font_catalog,font_preview,historical_font,historical_font_fingerprint,FontFace,FontFamily,FontWeight,FontSlant,HistoricalRole,LabelStyle};

#[test]
fn installed_historical_slot_fixture_has_native_glyphs_and_no_fake_faces(){
    // CI only: the source is deliberately an openly licensed DejaVu fixture,
    // not a claim that the original Panorama files were obtained/tested.
    if std::env::var_os("MAP_TEST_HISTORICAL_FONT_FIXTURE").is_none(){return;}
    let exact=FontFace{font_family:FontFamily::HistoricalCh122,font_weight:FontWeight::Bold,font_slant:FontSlant::Normal};
    let wrong=FontFace{font_weight:FontWeight::Regular,..exact};
    assert!(available_fonts().contains(&exact));assert!(!available_fonts().contains(&wrong));
    let entry=font_catalog().into_iter().find(|e|e.face==exact).unwrap();
    assert!(entry.installed_name.unwrap().contains("DejaVu"));
    let fallback=historical_font(HistoricalRole::Water);assert_eq!(fallback.font_family,FontFamily::LiberationSerif);
    assert!(entry.verified_release.is_none());
    assert_eq!(historical_font(HistoricalRole::MajorCity).font_family,FontFamily::DejaVuSansCondensed);
    // A valid but differently sourced file cannot be silently identified as the verified release.
    let preview=font_preview(exact).unwrap();
    assert_eq!(preview,font_preview(FontFace{font_family:FontFamily::DejaVuSansCondensed,..exact}).unwrap());
    let a=image::load_from_memory(&preview).unwrap().to_rgba8();assert!(a.pixels().filter(|p|p[3]>128).count()>200);
    assert!(font_preview(wrong).is_err());
    // Explicitly selecting a missing original is rejected; no hidden fallback.
    assert!(LabelStyle{font_family:FontFamily::HistoricalBm431,font_slant:FontSlant::Italic,..LabelStyle::default()}.validate().is_err());
    let identity=historical_font_fingerprint();assert_ne!(identity,&[0;32]);
    // Replacing an operator file while running must not mix cache generations.
    let path=std::path::PathBuf::from(std::env::var_os("MAP_HISTORICAL_FONT_DIR").unwrap()).join("Ch122.ttf");
    std::fs::write(path,b"not a font").unwrap();
    assert_eq!(font_preview(exact).unwrap(),preview);assert_eq!(historical_font_fingerprint(),identity);
}
