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

#[test]
fn actual_publisher_files_are_verified_when_operator_provides_release(){
    // Deliberately opt-in: the original TTF binaries are not in Git or the CI
    // environment. Run this with the owner's legally acquired private package.
    if std::env::var_os("MAP_TEST_VERIFIED_HISTORICAL_FONTS").is_none(){return;}
    let catalog=font_catalog();
    let verified=catalog.iter().filter(|e|e.verified_release==Some("TopoFonts 1.1.9 / 5.1")).collect::<Vec<_>>();
    assert_eq!(verified.len(),9);
    for entry in verified {
        let png=font_preview(entry.face).unwrap();
        let image=image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(),(384,48));
        assert!(image.pixels().filter(|p|p[3]>128).count()>200);
        assert!(entry.installed_name.is_some());
    }
    for (role,family) in [
        (HistoricalRole::MajorCity,FontFamily::HistoricalCh122),
        (HistoricalRole::Town,FontFamily::HistoricalT132),
        (HistoricalRole::Village,FontFamily::HistoricalT132),
        (HistoricalRole::Elevation,FontFamily::HistoricalT132),
        (HistoricalRole::Secondary,FontFamily::HistoricalP131),
        (HistoricalRole::SecondaryBold,FontFamily::HistoricalP152),
        (HistoricalRole::Water,FontFamily::HistoricalBm431),
        (HistoricalRole::Terrain,FontFamily::HistoricalD431),
        (HistoricalRole::Station,FontFamily::HistoricalD231),
        (HistoricalRole::SettlementItalic,FontFamily::HistoricalD432),
    ]{assert_eq!(historical_font(role).font_family,family);}
}
