use std::io::Write;
use std::path::Path;

use base64::Engine as _;
use serde_json::{Value, json};

use super::*;
use crate::{GridCoord, TileCollision, TileId};

fn image(path: &Path, width: u32, height: u32) {
    image::RgbaImage::from_pixel(width, height, image::Rgba([255, 255, 255, 255]))
        .save(path)
        .unwrap();
}

fn write(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn native_loads_sparse_tiles_objects_and_properties_and_validates_references() {
    let dir = tempfile::tempdir().unwrap();
    image(&dir.path().join("tile.png"), 2, 1);
    let path = dir.path().join("map.json");
    let mut map = json!({
        "version": 1, "tile_size": [2, 1],
        "bounds": {"min": [-1, -1], "size": [2, 2]},
        "tiles": [{"id": 7, "image": "tile.png", "region": {"x":0,"y":0,"width":2,"height":1}, "solid": true, "properties":{"speed": 3}}],
        "properties": {"title": "Farm", "difficulty": 2},
        "layers": [
            {"kind":"tiles","name":"ground","cells":[{"x":-1,"y":0,"tile":7,"flip_x":true}]},
            {"kind":"objects","name":"entities","visible":false,"objects":[{"id":3,"position":[1,2],"shape":"point"}]}
        ]
    });
    write(&path, &map);
    let loaded = LoadedMap::load_native(&path).unwrap();
    assert_eq!(
        loaded
            .tiles
            .tile(0, GridCoord::new(-1, 0))
            .unwrap()
            .unwrap()
            .id,
        TileId(7)
    );
    assert!(
        loaded
            .tiles
            .tile(0, GridCoord::new(-1, 0))
            .unwrap()
            .unwrap()
            .flip_x
    );
    assert_eq!(
        loaded
            .tiles
            .tileset()
            .get(TileId(7))
            .unwrap()
            .properties
            .collision,
        TileCollision::Solid
    );
    assert_eq!(loaded.properties["title"].value, "Farm");
    let MapLayerKind::Objects(objects) = &loaded.layers[1].kind else {
        panic!("object layer");
    };
    assert!(!objects[0].visible);
    assert_eq!(objects[0].shape, MapObjectShape::Point);
    map["layers"][0]["cells"][0]["tile"] = json!(8);
    write(&path, &map);
    assert!(LoadedMap::load_native(&path).is_err());
    map["layers"][0]["cells"][0]["tile"] = json!(7);
    map["layers"][0]["cells"][0]["x"] = json!(-2);
    write(&path, &map);
    assert!(LoadedMap::load_native(&path).is_err());
    map["bounds"]["size"] = json!([0, 2]);
    write(&path, &map);
    assert!(LoadedMap::load_native(&path).is_err());
}

fn compress(kind: &str, bytes: &[u8]) -> Vec<u8> {
    match kind {
        "zlib" => {
            let mut writer =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            writer.write_all(bytes).unwrap();
            writer.finish().unwrap()
        }
        "gzip" => {
            let mut writer =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            writer.write_all(bytes).unwrap();
            writer.finish().unwrap()
        }
        "zstd" => zstd::stream::encode_all(bytes, 1).unwrap(),
        "" => bytes.to_vec(),
        _ => unreachable!(),
    }
}

#[test]
fn tiled_loads_compressed_infinite_chunks_groups_collections_objects_and_properties() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("tiles")).unwrap();
    image(&dir.path().join("tiles").join("a.png"), 2, 2);
    image(&dir.path().join("tiles").join("b.png"), 3, 4);
    write(
        &dir.path().join("tiles").join("collection.json"),
        &json!({
            "tilewidth": 2, "tileheight": 2, "columns": 0, "tilecount": 2,
            "tileoffset": {"x":1,"y":2},
            "tiles":[
                {"id":0,"image":"a.png","properties":[{"name":"solid","type":"bool","value":true}],"animation":[{"tileid":0,"duration":100},{"tileid":1,"duration":200}]},
                {"id":1,"image":"b.png"}
            ]
        }),
    );
    let path = dir.path().join("map.json");
    let gids = [0xa000_0001_u32, 2, 0, 1];
    let bytes: Vec<_> = gids.into_iter().flat_map(u32::to_le_bytes).collect();
    for compression in ["", "zlib", "gzip", "zstd"] {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(compress(compression, &bytes));
        let map = json!({
            "orientation":"orthogonal","infinite":true,"width":0,"height":0,"tilewidth":2,"tileheight":2,
            "tilesets":[{"firstgid":1,"source":"tiles/collection.json"}],
            "properties":[{"name":"season","type":"string","value":"spring"}],
            "layers":[{"type":"group","name":"group","offsetx":10,"offsety":4,"opacity":0.5,"visible":true,"layers":[
                {"type":"tilelayer","name":"ground","opacity":0.5,"encoding":"base64","compression":compression,
                 "chunks":[{"x":-2,"y":-1,"width":2,"height":2,"data":encoded}]},
                {"type":"objectgroup","name":"objects","objects":[{"id":1,"x":3,"y":5,"rotation":90,"polygon":[{"x":0,"y":0},{"x":2,"y":3}],
                    "properties":[{"name":"target","type":"object","value":7}]}]}
            ]}]
        });
        write(&path, &map);
        let loaded = LoadedMap::load_tiled(&path).unwrap();
        let tile = loaded
            .tiles
            .tile(0, GridCoord::new(-2, 0))
            .unwrap()
            .unwrap();
        assert!(tile.flip_x && tile.flip_diagonal && !tile.flip_y);
        assert_eq!(
            loaded
                .tiles
                .tile(0, GridCoord::new(-1, 0))
                .unwrap()
                .unwrap()
                .id,
            TileId(2)
        );
        assert_eq!(
            loaded
                .tiles
                .tile(0, GridCoord::new(-1, -1))
                .unwrap()
                .unwrap()
                .id,
            TileId(1)
        );
        assert_eq!(
            loaded
                .tiles
                .tileset()
                .get(TileId(1))
                .unwrap()
                .properties
                .collision,
            TileCollision::Solid
        );
        assert_eq!(loaded.properties["season"].value, "spring");
        let MapLayerKind::Group(layers) = &loaded.layers[0].kind else {
            panic!("group");
        };
        assert_eq!(layers[0].opacity, 0.25);
        let MapLayerKind::Objects(objects) = &layers[1].kind else {
            panic!("objects");
        };
        assert_eq!(objects[0].position, Vec2::new(13.0, -9.0));
        assert!((objects[0].rotation + std::f32::consts::FRAC_PI_2).abs() < 0.00001);
        assert_eq!(
            objects[0].shape,
            MapObjectShape::Polygon(vec![Vec2::ZERO, Vec2::new(2.0, -3.0)])
        );
        assert_eq!(objects[0].properties["target"].value, 7);
    }
}

#[test]
fn tiled_finite_rows_and_rejections_are_checked() {
    let dir = tempfile::tempdir().unwrap();
    image(&dir.path().join("atlas.png"), 2, 1);
    let path = dir.path().join("map.json");
    let mut map = json!({
        "orientation":"orthogonal","width":2,"height":2,"tilewidth":1,"tileheight":1,
        "tilesets":[{"firstgid":1,"tilewidth":1,"tileheight":1,"tilecount":2,"columns":2,"image":"atlas.png"}],
        "layers":[{"type":"tilelayer","name":"ground","width":2,"height":2,"data":[1,0,2,1]},
                  {"type":"objectgroup","name":"objects","objects":[{"id":1,"x":0.5,"y":0.25,"width":1,"height":1}]}]
    });
    write(&path, &map);
    let loaded = LoadedMap::load_tiled(&path).unwrap();
    assert_eq!(
        loaded
            .tiles
            .tile(0, GridCoord::new(0, 1))
            .unwrap()
            .unwrap()
            .id,
        TileId(1)
    );
    assert_eq!(
        loaded
            .tiles
            .tile(0, GridCoord::new(0, 0))
            .unwrap()
            .unwrap()
            .id,
        TileId(2)
    );
    let MapLayerKind::Objects(objects) = &loaded.layers[1].kind else {
        panic!("objects");
    };
    assert_eq!(objects[0].position, Vec2::new(0.5, 1.75));
    map["layers"][0]["data"] = json!([1, 0, 2]);
    write(&path, &map);
    assert!(LoadedMap::load_tiled(&path).is_err());
    map["layers"][0]["data"] = json!([1, 0, 2, 99]);
    write(&path, &map);
    assert!(LoadedMap::load_tiled(&path).is_err());
    map["layers"][0]["data"] = json!([1, 0, 2, 1]);
    map["orientation"] = json!("isometric");
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Unsupported { .. })
    ));
}

#[test]
fn tiled_rejects_bad_compression_dimensions_and_unsupported_objects() {
    let dir = tempfile::tempdir().unwrap();
    image(&dir.path().join("atlas.png"), 1, 1);
    let path = dir.path().join("map.json");
    let mut map = json!({
        "orientation":"orthogonal","width":1,"height":1,"tilewidth":1,"tileheight":1,
        "tilesets":[{"firstgid":1,"tilewidth":1,"tileheight":1,"tilecount":1,"columns":1,"image":"atlas.png"}],
        "layers":[{"type":"tilelayer","name":"ground","width":1,"height":1,
            "encoding":"base64","compression":"zlib",
            "data":base64::engine::general_purpose::STANDARD.encode(compress("zlib", &[1,0,0,0,0]))}]
    });
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Invalid { .. })
    ));
    map["layers"][0]["data"] = json!("not-base64!");
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Invalid { .. })
    ));
    map["layers"][0] =
        json!({"type":"objectgroup","name":"objects","objects":[{"id":1,"x":0,"y":0,"gid":1}]});
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Unsupported { .. })
    ));
    map["layers"][0] =
        json!({"type":"tilelayer","name":"ground","x":1,"width":1,"height":1,"data":[0]});
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Invalid { .. })
    ));
    map["layers"][0]["x"] = json!(0);
    map["tilesets"][0]["tilerendersize"] = json!("grid");
    write(&path, &map);
    assert!(matches!(
        LoadedMap::load_tiled(&path),
        Err(MapLoadError::Unsupported { .. })
    ));
}
