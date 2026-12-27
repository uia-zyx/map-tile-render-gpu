//! Public import compatibility across the source-layout refactor: old and
//! canonical namespaces must refer to exactly the same underlying types.
use map_tile_render_gpu as map;

#[test]
fn legacy_and_grouped_library_modules_are_the_same_types() {
    let tile: map::tile::Tile = map::engine::tile::Tile::new(0, 0, 0).unwrap();
    let _: map::engine::tile::Tile = tile;
    let style: map::geometry::Style = map::engine::geometry::Style::default();
    let _: map::engine::geometry::Style = style;
    let label: map::labels::LabelStyle = map::style::labels::LabelStyle::default();
    let _: map::style::labels::LabelStyle = label;
    let request_id: fn() -> u64 = map::observability::request_id;
    assert_eq!(request_id(), map::infra::observability::request_id());
}
