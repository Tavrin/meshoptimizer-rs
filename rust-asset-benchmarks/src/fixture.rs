use std::fmt::Write;

pub fn grid(n: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut p = Vec::new();
    let mut ix = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            let h = ((x * 13 + z * 7 + x * z) % 23) as f32 / 32.;
            p.push([x as f32, h, z as f32]);
            if x < n && z < n {
                let a = z * (n + 1) + x;
                let b = a + n + 1;
                ix.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
    }
    (p, ix)
}

/// The original FBX 7.4 grid, with no authored normals.
pub fn fbx() -> String {
    let (p, ix) = grid(48);
    let mut data=String::from("; FBX 7.4.0 project file\nFBXHeaderExtension: {\n FBXHeaderVersion: 1003\n FBXVersion: 7400\n}\nObjects: {\n Geometry: 11, \"Geometry::Terrain\", \"Mesh\" {\n");
    writeln!(data, "  Vertices: *{} {{", p.len() * 3).unwrap();
    data.push_str("   a: ");
    for (i, v) in p.as_flattened().iter().enumerate() {
        if i != 0 {
            data.push(',');
        }
        write!(data, "{v}").unwrap();
    }
    writeln!(data, "\n  }}\n  PolygonVertexIndex: *{} {{", ix.len()).unwrap();
    data.push_str("   a: ");
    for (i, &idx) in ix.iter().enumerate() {
        if i != 0 {
            data.push(',');
        }
        let v = idx as i32;
        write!(data, "{}", if i % 3 == 2 { !v } else { v }).unwrap();
    }
    data.push_str("\n  }\n }\n Model: 12, \"Model::Terrain\", \"Mesh\" {\n  Version: 232\n }\n}\nConnections: {\n C: \"OO\",11,12\n C: \"OO\",12,0\n}\n");
    assert_eq!(data.len(), 97_981);
    data
}
