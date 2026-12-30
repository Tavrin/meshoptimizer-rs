//! Read an embedded glTF 2.0 triangle list and optimize its index order.
use meshoptimizer_rs::{optimize_vertex_cache, Workspace};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A complete, in-memory glTF. Supply the separate buffer via the reader closure.
    let json = br#"{
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"quad.bin","byteLength":60}],
        "bufferViews":[{"buffer":0,"byteLength":48},{"buffer":0,"byteOffset":48,"byteLength":12}],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5123,"count":6,"type":"SCALAR"}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
        "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0
    }"#;
    let mut bytes = Vec::new();
    for x in [0_f32, 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.] {
        bytes.extend(x.to_le_bytes());
    }
    for i in [0_u16, 1, 2, 0, 2, 3] {
        bytes.extend(i.to_le_bytes());
    }
    let file = gltf::Gltf::from_slice(json)?;
    let mut scratch = Workspace::default();
    for primitive in file.meshes().flat_map(|m| m.primitives()) {
        if primitive.mode() != gltf::mesh::Mode::Triangles {
            continue;
        }
        let reader = primitive.reader(|b| (b.index() == 0).then_some(bytes.as_slice()));
        let count = reader.read_positions().ok_or("missing POSITION")?.len();
        let indices = reader
            .read_indices()
            .ok_or("missing indices")?
            .into_u32()
            .collect::<Vec<_>>();
        let output = optimize_vertex_cache(&indices, count, &mut scratch)?;
        assert_eq!(output.len(), 6);
        assert!(output.iter().all(|&i| (i as usize) < count));
        println!("glTF: {} vertices, {} triangles", count, output.len() / 3);
    }
    Ok(())
}
