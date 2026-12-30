//! Integration-level decode checks against `lod-section-v3.bin`, a section
//! encoded by the server plugin's own `FullBuilder`/`Lod` classes against a
//! deterministic dummy world (rolling grass/dirt/stone terrain, minY -64).
//! The fixture is ground truth for the wire format: nothing in this crate
//! could have produced it.

/// Decodes the plugin-encoded fixture and checks the conversion inputs
/// against the world the harness encoded.
#[test]
fn plugin_encoded_section_decodes_to_the_dummy_world() {
    let bytes = include_bytes!("lod-section-v3.bin");
    let section = crate::fulldata::decode(bytes).expect("plugin-encoded section decodes");
    assert_eq!(
        section.mappings,
        [
            "minecraft:plains_DH-BSW_minecraft:air",
            "minecraft:plains_DH-BSW_minecraft:grass_block_STATE_{snowy:false}",
            "minecraft:plains_DH-BSW_minecraft:dirt",
            "minecraft:plains_DH-BSW_minecraft:stone",
        ]
    );
    let mut nonempty = 0;
    for i in 0..64 * 64 {
        if section.count[i] > 0 {
            nonempty += 1;
        }
    }
    assert_eq!(nonempty, 64 * 64, "every dummy-world column is filled");

    // The harness terrain: surface(x,z) = 64 + ((x*7+z*13+x*z) % 9 + 9) % 9 - 4,
    // relative to minY -64. Columns are air above the surface, then one grass,
    // three dirt and the stone underneath, contiguous and non-overlapping.
    let surface = |x: i32, z: i32| 64 + ((x * 7 + z * 13 + x * z) % 9 + 9) % 9 - 4 + 64;
    for x in [0i32, 1, 5, 32, 63] {
        for z in [0i32, 1, 17, 30, 63] {
            let column = x as usize * 64 + z as usize;
            let start = section.start[column] as usize;
            let end = start + section.count[column] as usize;
            assert_eq!(end - start, 4, "four runs per column in the dummy world");
            let s = surface(x, z);
            // Points are ordered top to bottom: air, grass, dirt, stone.
            let air = start;
            assert_eq!(section.bottom[air], s + 1, "air sits above the surface");
            let grass = start + 1;
            assert_eq!(section.bottom[grass], s);
            assert_eq!(section.height[grass], 1);
            let dirt = start + 2;
            assert_eq!(section.bottom[dirt], s - 3);
            assert_eq!(section.height[dirt], 3);
            let stone = start + 3;
            assert_eq!(section.bottom[stone], 0);
            assert_eq!(section.height[stone], s - 3);
            // Runs are contiguous: each bottom is the next run's top.
            for point in start..end - 1 {
                assert_eq!(
                    section.bottom[point],
                    section.bottom[point + 1] + section.height[point + 1],
                    "column runs stack without gaps"
                );
            }
            // Sky light on the air and grass runs, darkness underground.
            assert_eq!(section.light[air] & 0x0f, 15);
            assert_eq!(section.light[stone], 0);
        }
    }
}
