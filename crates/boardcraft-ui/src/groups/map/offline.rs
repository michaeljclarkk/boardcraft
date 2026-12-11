//! The packaged Protomaps world archive is the only basemap source. No HTTP,
//! remote fonts, sprites, geocoding or platform-specific map renderer is used.
use bytes::Bytes;
use geo_types::{Coord, Geometry, LineString, Polygon};
use gpui_kit::{
    App, Bounds, ContentMask, Hsla, PathBuilder, Pixels, TextAlign, Window, fill, point, px, rems,
};
use mvt_reader::{
    Reader,
    feature::{Feature, Value},
};
use pmtiles::{PmTilesReader, TileCoord, TileType};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
};

type TileKey = (u8, u32, u32);
type Archive = PmTilesReader<Bytes>;
const MAX_CACHED_TILES: usize = 96;
const MAX_LATITUDE: f64 = 85.05112878;

pub(super) fn project(longitude: f64, latitude: f64, zoom: f64) -> (f64, f64) {
    let world = 256. * 2_f64.powf(zoom);
    let sin = latitude
        .clamp(-MAX_LATITUDE, MAX_LATITUDE)
        .to_radians()
        .sin();
    (
        (longitude + 180.) / 360. * world,
        (0.5 - ((1. + sin) / (1. - sin)).ln() / (4. * std::f64::consts::PI)) * world,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    Earth,
    Vegetation,
    Water,
    Boundary,
    Road,
    Place,
}

struct Shape {
    layer: Layer,
    kind: String,
    geometry: Geometry<f32>,
    extent: f64,
    name: String,
    min_zoom: f64,
}

#[derive(Default)]
struct Tile {
    shapes: Vec<Shape>,
}

enum TileState {
    Loading,
    Ready(Arc<Tile>),
    Failed,
}

#[derive(Default)]
struct Cache {
    tiles: HashMap<TileKey, TileState>,
    order: VecDeque<TileKey>,
}

pub(super) struct Basemap {
    archive: Arc<Archive>,
    cache: Arc<Mutex<Cache>>,
}

impl Basemap {
    pub(super) fn new() -> Result<Self, String> {
        static ARCHIVE: OnceLock<Result<Arc<Archive>, String>> = OnceLock::new();
        let archive = ARCHIVE
            .get_or_init(|| {
                let reader = PmTilesReader::try_from_source(Bytes::from_static(include_bytes!(
                    "../../../assets/maps/world-z0-6.pmtiles"
                )))
                .map_err(|_| "The packaged offline map could not be read.".to_owned())?;
                let header = reader.get_header();
                if header.min_zoom != 0 || header.max_zoom != 6 || header.tile_type != TileType::Mvt
                {
                    return Err("The packaged offline map has an unsupported format.".into());
                }
                Ok(Arc::new(reader))
            })
            .clone()?;
        Ok(Self {
            archive,
            cache: Arc::new(Mutex::new(Cache::default())),
        })
    }

    fn tile(&self, key: TileKey, cx: &App) -> Result<Option<Arc<Tile>>, String> {
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| "The offline map cache is unavailable.".to_owned())?;
        match cache.tiles.get(&key) {
            Some(TileState::Ready(tile)) => return Ok(Some(tile.clone())),
            Some(TileState::Loading) => return Ok(None),
            Some(TileState::Failed) => {
                return Err("The offline map background is unavailable.".into());
            }
            None => {}
        }
        while cache.tiles.len() >= MAX_CACHED_TILES {
            let Some(oldest) = cache.order.pop_front() else {
                return Ok(None);
            };
            cache.tiles.remove(&oldest);
        }
        cache.tiles.insert(key, TileState::Loading);
        let archive = self.archive.clone();
        let shared = self.cache.clone();
        // Resolved viewport geometry requests only missing tiles. Decode off
        // the UI thread; the paint lifecycle asks for frames while they load.
        cx.background_executor()
            .spawn(async move {
                let tile = decode_tile(&archive, key);
                if let Ok(mut cache) = shared.lock() {
                    cache.tiles.insert(
                        key,
                        match tile {
                            Ok(tile) => TileState::Ready(Arc::new(tile)),
                            Err(_) => TileState::Failed,
                        },
                    );
                    cache.order.push_back(key);
                }
            })
            .detach();
        Ok(None)
    }

    pub(super) fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        longitude: f64,
        latitude: f64,
        zoom: f64,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        let palette = crate::theme::map_palette(cx);
        window.paint_quad(fill(bounds, palette.water));
        let data_zoom = zoom.floor().clamp(0., 6.) as u8;
        let scale = 2_f64.powf(zoom - f64::from(data_zoom));
        let tile_size = 256. * scale;
        if !tile_size.is_finite() || tile_size < 1. {
            return Ok(());
        }
        let (center_x, center_y) = project(longitude, latitude, zoom);
        let left = center_x - f64::from(bounds.size.width) / 2.;
        let top = center_y - f64::from(bounds.size.height) / 2.;
        let count = 1_i64 << data_zoom;
        let first_x = (left / tile_size).floor() as i64;
        let last_x = ((left + f64::from(bounds.size.width)) / tile_size).floor() as i64;
        let first_y = ((top / tile_size).floor() as i64).max(0);
        let last_y =
            (((top + f64::from(bounds.size.height)) / tile_size).floor() as i64).min(count - 1);
        let mut visible = Vec::new();
        let mut pending = false;
        for y in first_y..=last_y {
            for x in first_x..=last_x {
                let key = (data_zoom, x.rem_euclid(count) as u32, y as u32);
                if let Some(tile) = self.tile(key, cx)? {
                    visible.push((
                        tile,
                        f64::from(bounds.origin.x) + x as f64 * tile_size - left,
                        f64::from(bounds.origin.y) + y as f64 * tile_size - top,
                    ));
                } else {
                    pending = true;
                }
            }
        }
        if pending {
            window.request_animation_frame();
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for layer in [
                Layer::Earth,
                Layer::Vegetation,
                Layer::Water,
                Layer::Boundary,
                Layer::Road,
            ] {
                for (tile, x, y) in &visible {
                    for shape in tile.shapes.iter().filter(|shape| shape.layer == layer) {
                        let origin = (*x, *y);
                        let unit = tile_size / shape.extent;
                        match layer {
                            Layer::Earth | Layer::Vegetation | Layer::Water => {
                                let color = match layer {
                                    Layer::Earth => palette.land,
                                    Layer::Water => palette.water,
                                    _ => palette.vegetation,
                                };
                                draw_geometry(&shape.geometry, origin, unit, None, color, window);
                            }
                            Layer::Boundary => draw_geometry(
                                &shape.geometry,
                                origin,
                                unit,
                                Some(0.8),
                                palette.boundary,
                                window,
                            ),
                            Layer::Road => {
                                let major = matches!(
                                    shape.kind.as_str(),
                                    "highway" | "major_road" | "motorway" | "trunk" | "primary"
                                );
                                let width = if major { 1.8 } else { 1. };
                                draw_geometry(
                                    &shape.geometry,
                                    origin,
                                    unit,
                                    Some(width + 1.2),
                                    palette.road_outline,
                                    window,
                                );
                                draw_geometry(
                                    &shape.geometry,
                                    origin,
                                    unit,
                                    Some(width),
                                    if major {
                                        palette.major_road
                                    } else {
                                        palette.road
                                    },
                                    window,
                                );
                            }
                            Layer::Place => {}
                        }
                    }
                }
            }
            paint_labels(&visible, tile_size, zoom, bounds, palette.text, window, cx)
        })
    }
}

fn property<'a>(feature: &'a Feature, keys: &[&str]) -> Option<&'a Value> {
    let properties = feature.properties.as_ref()?;
    keys.iter().find_map(|key| properties.get(*key))
}

fn string_property(feature: &Feature, keys: &[&str]) -> String {
    match property(feature, keys) {
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    }
}

fn decode_tile(archive: &Archive, (z, x, y): TileKey) -> Result<Tile, String> {
    let coordinate = TileCoord::new(z, x, y).map_err(|error| error.to_string())?;
    let Some(bytes) = archive
        .get_tile_decompressed(coordinate)
        .map_err(|error| error.to_string())?
    else {
        return Ok(Tile::default());
    };
    let reader = Reader::new(bytes.to_vec()).map_err(|error| error.to_string())?;
    let mut shapes = Vec::new();
    for layer in reader
        .get_layer_metadata()
        .map_err(|error| error.to_string())?
    {
        let kind = match layer.name.as_str() {
            "earth" => Layer::Earth,
            "landcover" | "landuse" => Layer::Vegetation,
            "water" => Layer::Water,
            "boundaries" => Layer::Boundary,
            "roads" => Layer::Road,
            "places" => Layer::Place,
            _ => continue,
        };
        if layer.extent == 0 {
            return Err("Invalid offline map tile extent.".into());
        }
        for feature in reader
            .get_features(layer.layer_index)
            .map_err(|error| error.to_string())?
        {
            let feature_kind = string_property(&feature, &["kind", "pmap:kind"]);
            if kind == Layer::Vegetation
                && !matches!(
                    feature_kind.as_str(),
                    "forest"
                        | "wood"
                        | "park"
                        | "grassland"
                        | "nature_reserve"
                        | "national_park"
                        | "scrub"
                        | "grass"
                )
            {
                continue;
            }
            let name = if kind == Layer::Place {
                string_property(&feature, &["name:en", "name", "name:latin"])
            } else {
                String::new()
            };
            let min_zoom = match property(&feature, &["pmap:min_zoom", "min_zoom"]) {
                Some(Value::Double(value)) => *value,
                Some(Value::Float(value)) => f64::from(*value),
                Some(Value::Int(value) | Value::SInt(value)) => *value as f64,
                Some(Value::UInt(value)) => *value as f64,
                _ => 0.,
            };
            shapes.push(Shape {
                layer: kind,
                kind: feature_kind,
                geometry: feature.geometry,
                extent: f64::from(layer.extent),
                name,
                min_zoom,
            });
        }
    }
    Ok(Tile { shapes })
}

fn add_line(
    builder: &mut PathBuilder,
    line: &LineString<f32>,
    origin: (f64, f64),
    scale: f64,
    closed: bool,
) {
    let mut points = line.0.iter();
    let position = |coordinate: &Coord<f32>| {
        point(
            px((origin.0 + f64::from(coordinate.x) * scale) as f32),
            px((origin.1 + f64::from(coordinate.y) * scale) as f32),
        )
    };
    if let Some(first) = points.next() {
        builder.move_to(position(first));
        for coordinate in points {
            builder.line_to(position(coordinate));
        }
        if closed {
            builder.close();
        }
    }
}

fn add_polygon(builder: &mut PathBuilder, polygon: &Polygon<f32>, origin: (f64, f64), scale: f64) {
    add_line(builder, polygon.exterior(), origin, scale, true);
    for ring in polygon.interiors() {
        add_line(builder, ring, origin, scale, true);
    }
}

fn draw_geometry(
    geometry: &Geometry<f32>,
    origin: (f64, f64),
    scale: f64,
    stroke: Option<f32>,
    color: Hsla,
    window: &mut Window,
) {
    // Tile coordinates and cartographic strokes are map data in physical pixels,
    // independent of the application's rem zoom and its product controls.
    let mut path = stroke.map_or_else(PathBuilder::fill, |width| PathBuilder::stroke(px(width)));
    match geometry {
        Geometry::Polygon(polygon) => add_polygon(&mut path, polygon, origin, scale),
        Geometry::MultiPolygon(polygons) => {
            for polygon in &polygons.0 {
                add_polygon(&mut path, polygon, origin, scale);
            }
        }
        Geometry::LineString(line) => add_line(&mut path, line, origin, scale, false),
        Geometry::MultiLineString(lines) => {
            for line in &lines.0 {
                add_line(&mut path, line, origin, scale, false);
            }
        }
        _ => return,
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn label_positions(geometry: &Geometry<f32>) -> &[geo_types::Point<f32>] {
    match geometry {
        Geometry::Point(position) => std::slice::from_ref(position),
        Geometry::MultiPoint(positions) => &positions.0,
        _ => &[],
    }
}

fn paint_labels(
    visible: &[(Arc<Tile>, f64, f64)],
    tile_size: f64,
    zoom: f64,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let mut labels = Vec::new();
    for (tile, x, y) in visible {
        for shape in tile.shapes.iter().filter(|shape| {
            shape.layer == Layer::Place && !shape.name.is_empty() && shape.min_zoom <= zoom
        }) {
            let scale = tile_size / shape.extent;
            for position in label_positions(&shape.geometry) {
                let position = point(
                    px((*x + f64::from(position.x()) * scale) as f32),
                    px((*y + f64::from(position.y()) * scale) as f32),
                );
                if bounds.contains(&position) {
                    labels.push((shape, position));
                }
            }
        }
    }
    labels.sort_by(|(a, _), (b, _)| a.min_zoom.total_cmp(&b.min_zoom).then(a.name.cmp(&b.name)));
    let mut occupied: Vec<Bounds<Pixels>> = Vec::new();
    let mut style = window.text_style();
    style.color = color;
    let font_size = rems(0.75).to_pixels(window.rem_size());
    let line_height = font_size * 1.25;
    for (shape, position) in labels {
        let line = window.text_system().shape_line(
            shape.name.clone().into(),
            font_size,
            &[style.to_run(shape.name.len())],
            None,
        );
        let origin = point(position.x - line.width / 2., position.y - line_height / 2.);
        let rect = Bounds::new(
            origin,
            gpui_kit::size(line.width + px(8.), line_height + px(4.)),
        );
        if occupied.iter().any(|other| rect.intersects(other)) {
            continue;
        }
        line.paint(origin, line_height, TextAlign::Left, None, window, cx)
            .map_err(|_| "Offline map labels could not be drawn.".to_owned())?;
        occupied.push(rect);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packaged_world_archive_has_local_earth_roads_and_place_labels() {
        let map = Basemap::new().expect("packaged offline world map");
        assert_eq!(map.archive.get_header().max_zoom, 6);
        // Brisbane uses the same bundled data at every client, including wasm.
        let (x, y) = project(153.0251, -27.4698, 6.);
        let tile = decode_tile(
            &map.archive,
            (6, (x / 256.).floor() as u32, (y / 256.).floor() as u32),
        )
        .expect("Brisbane vector tile");
        assert!(tile.shapes.iter().any(|shape| shape.layer == Layer::Earth));
        assert!(tile.shapes.iter().any(|shape| shape.layer == Layer::Road));
        assert!(tile.shapes.iter().any(|shape| {
            shape.layer == Layer::Place
                && shape.name == "Brisbane"
                && shape.min_zoom <= 6.
                && !label_positions(&shape.geometry).is_empty()
        }));
        assert_eq!(project(0., 0., 0.), (128., 128.));
        assert_eq!(project(0., 90., 2.), project(0., MAX_LATITUDE, 2.));
    }
}
