use super::support::{run, run_field, used_bindings};
use crate::heightfield::Field;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn carrier_flag_has_no_metal_partial_word_padding() -> TestResult {
    let module = naga::front::wgsl::parse_str(&crate::shader::source())?;
    let sample = module
        .types
        .iter()
        .find(|(_, ty)| ty.name.as_deref() == Some("SceneSample"))
        .ok_or("missing scene sample")?
        .1;
    let naga::TypeInner::Struct { members, span } = &sample.inner else {
        return Err("scene sample is not a struct".into());
    };
    let flag = members
        .iter()
        .find(|member| member.name.as_deref() == Some("base_hit"))
        .ok_or("missing carrier flag")?;
    assert_eq!(*span, flag.offset + 4);
    assert!(matches!(
        module.types[flag.ty].inner,
        naga::TypeInner::Scalar(naga::Scalar {
            kind: naga::ScalarKind::Uint,
            width: 4
        })
    ));
    Ok(())
}

#[test]
fn material_bumps_keep_the_carrier_side_across_view_tangencies() -> TestResult {
    let mut rays = Vec::new();
    let mut expected = Vec::new();
    for kind in [1_u8, 2, 3, 5] {
        for side in [-1.0, 1.0] {
            for axis in 0..2 {
                for z in [-0.0001, 0.0001] {
                    let mut ray = [0.0; 8];
                    ray[0] = f32::from(kind);
                    ray[1 + axis] = 0.6 * side;
                    ray[3] = -0.8 * side;
                    ray[4 + axis] = 1.0;
                    ray[6] = z;
                    rays.push(ray);
                    expected.push((axis, if kind == 5 { side } else { 1.0 }));
                }
            }
        }
    }
    let q = run("verify_surface_side", &rays, rays.len() * 16)?;
    for (i, (row, (axis, side))) in q.chunks_exact(16).zip(expected).enumerate() {
        assert!(row[axis + 1] * side > 0.9999, "flipped bump {i}: {row:?}");
        assert!(row[3].abs() < 0.0002, "lost detail {i}: {row:?}");
    }
    Ok(())
}

#[test]
fn relief_and_shading_rules_come_from_material_data() {
    for source in [
        include_str!("../shaders/materials/texh.wgsl"),
        include_str!("../shaders/materials/layered.wgsl"),
        include_str!("../shaders/materials/leaf.wgsl"),
        include_str!("../shaders/materials/shadow.wgsl"),
        include_str!("../shaders/render.wgsl"),
        include_str!("../shaders/scene.wgsl"),
    ] {
        for rule in [
            "params.w==1.0",
            "params.w==2.0",
            "material==0u",
            "material==1u",
            "identity.x!=2u",
            "min(0.0,height)",
        ] {
            assert!(!source.contains(rule), "material-specific rule: {rule}");
        }
    }
}

fn close_brick_rays() -> Vec<[f32; 8]> {
    let (sin, cos) = 0.87_f32.sin_cos();
    let mut rays = Vec::new();
    for (x, y) in [-0.3_f32, -0.1, 0.1, 0.3]
        .into_iter()
        .flat_map(|x| [-0.3_f32, -0.1, 0.1, 0.3].map(|y| (x, y)))
    {
        for (a, b) in [-0.15_f32, -0.05, 0.05, 0.15]
            .into_iter()
            .flat_map(|a| [-0.15_f32, -0.05, 0.05, 0.15].map(|b| (a, b)))
        {
            rays.push([x, y, 0.005, 1.0, sin + a, b, -cos, 5.0]);
        }
    }
    rays
}

#[test]
fn close_brick_relief_draws_shown_spots_near_their_own_depth() -> TestResult {
    let rays = close_brick_rays();
    let q = run("verify_texh_borrow", &rays, rays.len() * 16)?;
    let mut error: Vec<f32> = q
        .chunks_exact(16)
        .filter(|row| row[0] > 0.5)
        .map(|row| (row[1] - row[2]).abs())
        .collect();
    assert!(
        error.len() == rays.len(),
        "missed brick rays: {}",
        error.len()
    );
    error.sort_by(f32::total_cmp);
    let (median, tail) = (error[error.len() / 2], error[error.len() * 9 / 10]);
    assert!(
        median < 7.5e-5,
        "shown spots borrow depth from elsewhere: median {median} m, p90 {tail} m"
    );
    Ok(())
}

#[test]
fn flat_texh_draws_carrier_depth_and_keeps_leaf_cutout() -> TestResult {
    let mut rays = close_brick_rays();
    let bricks = rays.len();
    // Leaf card centre, then its uncovered corners.
    for [x, y] in [
        [0.0, 0.0],
        [-0.96, -0.96],
        [0.96, -0.96],
        [-0.96, 0.96],
        [0.96, 0.96],
    ] {
        rays.push([x, y, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0]);
    }
    let q = run("verify_texh_flat", &rays, rays.len() * 16)?;
    for (i, row) in q.chunks_exact(16).enumerate() {
        assert!(
            (row[0] > 0.5) == (i <= bricks) && row[1] == 0.0,
            "ray {i}: {row:?}"
        );
    }
    Ok(())
}

#[test]
fn relief_normal_stencils_bound_byte_error_without_blurring_color() -> TestResult {
    let fine = (0.0064 / 0.042) * std::f32::consts::SQRT_2 / 255.0;
    let coarse = (0.125 * 0.5) / 255.0;
    let rays = [
        [1.0 / 512.0, fine, 0.17, 0.31, 5.0, 0.0, 0.0, 0.0],
        [1.0 / 512.0, -fine, 0.13, 0.53, 5.0, 0.0, 0.0, 0.0],
        [1.0 / 512.0, coarse, 0.71, 0.77, 4.0, 0.0, 0.0, 0.0],
        [1.0 / 512.0, 0.0, 0.32, 0.27, 4.0, 0.0, 0.0, 0.0],
        [1.0 / 32.0, fine, 0.14, 0.88, 5.0, 4.0, 0.0, 0.0],
        [1.0 / 512.0, fine, 0.13, 0.23, 2.0, 0.0, 0.0, 0.0],
        [0.5, fine, 0.17, 0.31, 5.0, 9.0, 0.0, 0.0],
    ];
    let q = run("verify_slope_precision", &rays, rays.len() * 16)?;
    let mut changed = false;
    for (row, ray) in q.chunks_exact(16).zip(rays) {
        let support = row[0];
        assert!(support >= ray[0]);
        assert!(support <= ray[0].max(16.0 * ray[1].abs()) * (1.0 + 1e-6));
        assert!(
            ray[1].abs() / (2.0 * support) <= 1.0 / 32.0 + 1e-6,
            "quantized height still jumps the shading slope: {ray:?}, {row:?}"
        );
        assert_eq!(
            row[4..8].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            row[8..12].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "normal precision changed color or height"
        );
        changed |= (row[12] - row[13]).abs() > 1e-3;
    }
    assert!(changed, "shading still uses the raw height differential");
    Ok(())
}

#[test]
fn shading_footprint_covers_direct_relief_depth_and_warp() -> TestResult {
    let rays = [
        [0.001, -0.006, 0.6, 0.0, 0.001, 0.0, 0.0, 0.0],
        [0.001, -0.006, 0.6, 2.0, 0.001, 0.0, 0.0, 0.0],
        [0.001, 0.006, -0.6, -2.0, 0.001, 3.0, 0.0, 0.0],
        [0.01, 0.0, 1.0, 20.0, 0.001, 0.0, 0.0, 0.0],
        [0.001, -0.006, 0.02, 2.0, 0.001, 3.0, 0.0, 0.0],
        [0.001, -0.000_006, 0.002, 2.0, 0.001, 3.0, 0.0, 0.0],
        [0.001, 0.0001, 0.6, 0.0, 0.001, 0.0, 0.0, 0.0],
        [0.001, -0.006, 0.6, 2.0, 0.0, 0.0, 0.0, 0.0],
    ];
    let q = run("verify_texh_filter", &rays, rays.len() * 16)?;
    for (i, (row, ray)) in q.chunks_exact(16).zip(rays).enumerate() {
        let [distance, height, cosine, slope_x, pixel, slope_y, ..] = ray.map(f64::from);
        let sine = cosine.mul_add(-cosine, 1.0).max(0.0).sqrt();
        let direction = [sine, 0.0, -cosine];
        // Independent finite differences of the direct map of a sloped height field.
        let map = |vector: [f64; 3]| {
            let length = vector.iter().map(|v| v * v).sum::<f64>().sqrt();
            let vector = vector.map(|v| v / length);
            let carrier = -distance * cosine / vector[2];
            let height = (slope_y * carrier).mul_add(
                vector[1],
                slope_x.mul_add(distance.mul_add(-sine, carrier * vector[0]), height),
            );
            let depth = height.mul_add(vector[2] / (vector[2] * vector[2]).max(0.0025), carrier);
            [depth * vector[0], depth * vector[1]]
        };
        let difference = |axis: [f64; 3]| {
            let plus = map(std::array::from_fn(|j| axis[j].mul_add(1e-6, direction[j])));
            let minus = map(std::array::from_fn(|j| {
                axis[j].mul_add(-1e-6, direction[j])
            }));
            [(plus[0] - minus[0]) / 2e-6, (plus[1] - minus[1]) / 2e-6]
        };
        let dx = difference([cosine.abs(), 0.0, cosine.signum() * sine]);
        let dy = difference([0.0, 1.0, 0.0]);
        let xx = dx[1].mul_add(dx[1], dx[0] * dx[0]);
        let xy = dx[1].mul_add(dy[1], dx[0] * dy[0]);
        let yy = dy[1].mul_add(dy[1], dy[0] * dy[0]);
        let stretch = (0.5 * (xx + yy + (4.0 * xy).mul_add(xy, (xx - yy).powi(2)).sqrt())).sqrt();
        let depth = height.mul_add(-cosine / (cosine * cosine).max(0.0025), distance);
        let expected = (pixel * stretch)
            .max(pixel * distance.max(depth) / cosine.abs().max(0.01))
            .max(1e-30);
        assert!(
            (f64::from(row[0]) / expected - 1.0).abs() < 1e-5,
            "wrong direct-warp filter {i}: {row:?}, expected {expected}"
        );
    }
    Ok(())
}

fn data(height: [u8; 4], coverage: [u8; 4]) -> [u8; 40] {
    let mut result = [0; 40];
    for (i, pixels) in [height, [128; 4], [128; 4], [128; 4], coverage]
        .into_iter()
        .enumerate()
    {
        let at = i * 8;
        result[at..at + 4].copy_from_slice(&pixels);
        result[at + 4] = *pixels.iter().min().unwrap_or(&0);
        result[at + 5] = *pixels.iter().max().unwrap_or(&255);
    }
    result
}

#[test]
#[expect(
    clippy::cast_possible_truncation,
    reason = "World reference rays narrow once at the GPU boundary"
)]
fn leaf_envelope_culls_only_irrelevant_rays_and_depths() -> TestResult {
    let cases = [
        ([1.5, 0.0, 1.0], [0.0, 0.0, -1.0], 4.0, false),
        ([0.2, 0.3, 1.0], [0.0, 0.0, -1.0], 4.0, true),
        ([0.2, 0.3, -1.0], [0.0, 0.0, -1.0], 4.0, false),
        ([1.02, 0.0, 0.02], [0.0, 0.0, -1.0], 4.0, true),
        ([0.2, 0.3, 0.0001], [1.0, 0.0, -0.0001], 4.0, true),
        ([0.2, 0.3, 0.02], [1.0, 0.0, 0.0], 4.0, true),
        ([0.2, 0.3, 1.0], [0.0, 0.0, -1.0], 0.5, false),
        ([1.08, 0.0, 20.0], [0.0, 0.0, -1.0], 40.0, false),
    ];
    let mut rays = Vec::new();
    for mode in 0_u8..18 {
        let pose = mode % 9;
        let angle: f64 = if pose >= 3 { 0.73 } else { 0.0 };
        let (sin, cos) = angle.sin_cos();
        let size = if pose >= 6 { 0.035 } else { 0.07 };
        let transform = |p: [f64; 3]| {
            let [x, y, z] = match mode % 3 {
                1 => [p[2], p[0], p[1]],
                2 => [p[1], p[2], p[0]],
                _ => p,
            };
            [sin.mul_add(z, cos * x), y, sin.mul_add(-x, cos * z)]
        };
        for (o, d, limit, _) in cases {
            let o = transform(o).map(|v| v * size);
            let d = transform(d);
            rays.push([
                (1.0 + o[0]) as f32,
                (1.0 + o[1]) as f32,
                o[2] as f32,
                f32::from(mode),
                d[0] as f32,
                d[1] as f32,
                d[2] as f32,
                (limit * size) as f32,
            ]);
        }
    }
    let q = run("verify_leaf_culling", &rays, rays.len() * 16)?;
    for (i, row) in q.chunks_exact(16).enumerate() {
        let selected = i / cases.len() >= 9;
        let case = i % cases.len();
        let outline = selected && case == 7;
        // Only the chord outside the coverage outline is certain; a grazing ray over the card may meet raised relief.
        let edge_miss = !selected && case == 3;
        assert_eq!(
            row[0] > 0.5,
            (cases[case].3 && !edge_miss) || outline,
            "case {i}: {row:?}"
        );
        if outline {
            assert!(row[4] > 0.5, "missing original outline: {i}: {row:?}");
        }
        assert!(
            row[0] > 0.5 || row[1] < 0.5 || row[2] > rays[i][7],
            "culled a nearer hit: {i}: {row:?}"
        );
    }
    let bytes = data([255; 4], [255; 4]);
    let field = Field::new(&bytes, 2, &[0.125, 0.0, 0.0, 0.0], [0.0; 2])?;
    let q = run_field("verify_leaf_culling", &rays[3..5], 32, field)?;
    assert!(
        q[0] > 0.5 && q[16] > 0.5,
        "opaque boundary was culled: {q:?}"
    );
    Ok(())
}

#[test]
fn leaf_height_orders_wait_for_visible_bounded_amplitude() -> TestResult {
    let bound = (1.0_f32 / 32768.0) * (128.0 / 255.0);
    let spans = [0.01, bound * 8.0, bound * 3.0, bound * 2.0, 0.0];
    let inputs: Vec<_> = spans
        .into_iter()
        .map(|span| [0.317, 0.419, span, 0.0, 0.0, 0.0, 0.0, 0.0])
        .collect();
    let q = run("verify_height_lod", &inputs, inputs.len() * 16)?;
    for row in q.chunks_exact(16) {
        assert!(row.iter().all(|v| v.is_finite()));
        assert_eq!(row[0].to_bits(), 1_f32.to_bits());
    }
    assert_eq!(
        &q[1..4],
        &[0.0; 3],
        "subpixel height orders loaded too early"
    );
    assert_eq!(q[19].to_bits(), 0);
    assert!(q[35] > 0.0 && q[35] < 1.0, "detail must fade smoothly");
    assert_eq!(q[51].to_bits(), 1_f32.to_bits());
    assert_eq!(&q[65..68], &[1.0; 3], "full close-up strength lost");
    assert!((q[68] - q[69]).abs() < 1e-7);
    assert!(
        (q[4] - q[5]).abs() > 1e-7,
        "far height still evaluates the complete field"
    );
    let bytes = data([0; 4], [255; 4]);
    let amplitudes = [0.125, 1.0 / 1024.0, 1.0 / 8192.0, 1.0 / 32768.0];
    let field = Field::new(&bytes, 2, &amplitudes, [0.0; 2])?;
    let q = run_field(
        "verify_height_lod",
        &[[0.6, 0.65, 0.0, 0.08, 0.01, 0.0, 0.0, 0.0]],
        16,
        field,
    )?;
    let remaining = amplitudes[1..].iter().sum::<f64>() * (128.0 / 255.0);
    let expected = 0.01 * (0.08 + 0.125 * 128.0 / 255.0 - remaining);
    assert!(
        (f64::from(q[8]) - expected).abs() < 1e-7,
        "macro envelope admitted fine heights too early: {q:?}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only nesting and calls matter among naga's many statement kinds"
)]
fn displacement_and_shading_do_not_iterate_the_ray_or_recurse() -> TestResult {
    let module = naga::front::wgsl::parse_str(&crate::shader::source())?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)?; // WGSL validation rejects recursion.
    let mut functions: Vec<_> = module
        .functions
        .iter()
        .filter_map(|(handle, function)| {
            matches!(
                function.name.as_deref(),
                Some("material_texh" | "texh_surface")
            )
            .then_some((handle, false))
        })
        .collect();
    assert_eq!(functions.len(), 2);
    let mut seen = std::collections::BTreeSet::new();
    while let Some((handle, candidate)) = functions.pop() {
        let function = &module.functions[handle];
        let candidate = candidate || function.name.as_deref() == Some("material_texh_depth");
        if !seen.insert((handle, candidate)) {
            continue;
        }
        assert!(
            !candidate
                || !matches!(
                    function.name.as_deref(),
                    Some(
                        "hf_slope"
                            | "hf_gradient_lod"
                            | "material_layers"
                            | "layered_material"
                            | "leaf_material"
                    )
                ),
            "candidate shades before nearest-hit selection: {:?}",
            function.name
        );
        // Fixed passes over sample taps, projections, or material levels are not a ray search.
        let sampling = matches!(
            function.name.as_deref(),
            Some(
                "material_tile"
                    | "material_layer"
                    | "material_layers"
                    | "leaf_material"
                    | "texh_sample"
                    | "texh_walls"
                    | "texh_height"
                    | "material_texh_depth"
            )
        );
        let mut loops = 0;
        let mut blocks = vec![&function.body];
        while let Some(block) = blocks.pop() {
            for statement in block {
                match statement {
                    naga::Statement::Loop {
                        body, continuing, ..
                    } if sampling && loops == 0 => {
                        loops += 1;
                        blocks.extend([body, continuing]);
                    }
                    naga::Statement::Loop { .. } => {
                        return Err(format!("unexpected loop in {:?}", function.name).into());
                    }
                    naga::Statement::Block(body) => blocks.push(body),
                    naga::Statement::If { accept, reject, .. } => blocks.extend([accept, reject]),
                    naga::Statement::Switch { cases, .. } => {
                        blocks.extend(cases.iter().map(|case| &case.body));
                    }
                    naga::Statement::Call { function, .. } => {
                        functions.push((*function, candidate));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

#[test]
fn render_stages_keep_the_live_host_binding_contract() -> TestResult {
    let module = naga::front::wgsl::parse_str(&crate::shader::source())?;
    let stride = module.types.iter().find_map(|(_, ty)| {
        if ty.name.as_deref() == Some("DrawPixel")
            && let naga::TypeInner::Struct { span, .. } = ty.inner
        {
            return Some(span);
        }
        None
    });
    assert_eq!(stride, Some(crate::shader::DRAW_PIXEL_BYTES));
    for (entry, bindings) in crate::shader::DRAW_STAGES {
        assert_eq!(
            used_bindings(entry)?,
            bindings.iter().copied().collect(),
            "{entry}"
        );
        assert!(
            module
                .entry_points
                .iter()
                .any(|stage| { stage.name == entry && stage.workgroup_size == [8, 8, 1] })
        );
    }
    Ok(())
}

#[test]
fn direct_texh_uses_the_carrier_height_without_searching_for_a_root() -> TestResult {
    let bytes = data([128, 255, 128, 255], [255; 4]);
    let field = Field::new(&bytes, 2, &[255.0 / 1024.0, 0.0, 0.0, 0.0], [0.0; 2])?;
    let q = run_field(
        "verify_material_hit",
        &[[-0.6, 0.0, 0.3, 2.0, 0.6, 0.0, -0.8, 5.0]],
        16,
        field,
    )?;
    let height = field.uv([0.3125, 0.5])?.height;
    let expected = 0.375 - height / 0.8;
    assert!(
        q[0] > 0.5 && (f64::from(q[1]) - expected).abs() < 2e-6,
        "{q:?}"
    );
    assert!((q[8] - 0.5_f32.mul_add(q[4], 0.5)).abs() < 1e-6);
    assert!(q[12] < -0.05 && q[14] > 0.98);
    Ok(())
}

#[test]
fn texh_shares_shifted_uv_rgb_and_normals_without_geometry_switches() -> TestResult {
    let source = include_str!("../shaders/materials/texh.wgsl");
    assert!(
        ["plane_", "sphere_", "goursat_", "identity.y"]
            .iter()
            .all(|name| !source.contains(name))
    );
    let bytes = data([128, 255, 128, 255], [255; 4]);
    let field = Field::new(&bytes, 2, &[255.0 / 1024.0, 0.0, 0.0, 0.0], [0.0; 2])?;
    let rays = [[-0.6, 0.0, 0.3, 2.0, 0.6, 0.0, -0.8, 5.0]];
    let leaf = run_field("verify_material_color", &rays, 16, field)?;
    let brick = run(
        "verify_material_color",
        &[[0.0, 0.1, 0.02, 1.0, 0.6, 0.0, -0.8, 5.0]],
        16,
    )?;
    for color in [&leaf, &brick] {
        assert!(color[3] > 0.5, "{color:?}");
        for i in 0..3 {
            assert!((color[i] - color[4 + i]).abs() < 2e-5, "{color:?}");
        }
        assert!((color[12] - color[14]).abs() > 1e-5, "{color:?}");
    }
    Ok(())
}

#[test]
fn displaced_leaf_normals_blend_across_bilinear_texel_boundaries() -> TestResult {
    let bytes = data([128, 255, 128, 255], [255; 4]);
    let field = Field::new(&bytes, 2, &[255.0 / 1024.0, 0.0, 0.0, 0.0], [0.0; 2])?;
    let rays = [
        [-1.0 / 1024.0, 0.0, 0.3, 2.0, 0.0, 0.0, -1.0, 5.0],
        [1.0 / 1024.0, 0.0, 0.3, 2.0, 0.0, 0.0, -1.0, 5.0],
    ];
    let q = run_field("verify_material_hit", &rays, 32, field)?;
    assert!(q[0] > 0.5 && q[16] > 0.5, "{q:?}");
    assert!(
        q[12] < -0.02 && q[28] < -0.02,
        "lost interpolated slope: {q:?}"
    );
    let jump = (q[12] - q[28]).hypot(q[13] - q[29]).hypot(q[14] - q[30]);
    assert!(jump < 0.001, "faceted normal jump: {jump}; {q:?}");
    Ok(())
}
#[test]
fn direct_texh_preserves_zero_and_constant_height_on_distinct_carriers() -> TestResult {
    let rays = [
        [0.0, 0.0, 2.0, 2.0, 0.0, 0.0, -1.0, 1.0],
        [0.3, 1.0, 0.2, 2.0, 0.0, -1.0, 0.0, 3.0],
        [0.2, 0.3, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0],
        [1.0, 1.0, 3.0, 2.0, 0.0, 0.0, -1.0, 2.0],
        [1.0, 1.0, 3.0, 2.0, 0.0, 0.0, -1.0, 2.25],
        [1.0, 1.0, 3.0, 2.0, 0.0, 0.0, -1.0, 2.0625],
    ];
    let bytes = data([160; 4], [255; 4]);
    for amplitude in [0.0, 255.0 / 32768.0] {
        let amplitudes = [amplitude, 0.0, 0.0, 0.0];
        let field = Field::new(&bytes, 2, &amplitudes, [0.0; 2])?;
        for q in run_field("verify_material_hit", &rays, rays.len() * 16, field)?.chunks_exact(16) {
            assert!(
                q.iter().all(|v| v.is_finite()) && q[0] > 0.5 && q[11] > 0.5,
                "{q:?}"
            );
            assert!(
                (f64::from(q[2] - q[1]) - 32.0 * amplitude / 255.0).abs() < 5e-5,
                "{q:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn leaf_direct_depth_keeps_every_centered_height_band() -> TestResult {
    let mut bytes = data([133; 4], [255; 4]);
    for (order, value) in [133, 137, 147, 157].into_iter().enumerate() {
        bytes[order * 8..order * 8 + 6].fill(value);
    }
    let field = Field::new(
        &bytes,
        2,
        &[0.125, 1.0 / 1024.0, 1.0 / 8192.0, 1.0 / 32768.0],
        [0.0; 2],
    )?;
    let expected = field.uv([0.6, 0.65])?.height;
    let q = run_field(
        "verify_material_hit_full",
        &[[0.2, 0.3, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0]],
        16,
        field,
    )?;
    assert!(
        q[0] > 0.5 && (f64::from(q[6]) - expected).abs() < 1e-6,
        "{q:?}"
    );
    Ok(())
}

#[test]
fn leaf_source_depth_uses_the_carrier_sample_and_preserves_cutout() -> TestResult {
    let rays = [
        [0.012, -0.217, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0],
        [-25.0 / 256.0, 114.0 / 256.0, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0],
        [0.012, -0.217, -1.0, 2.0, 0.0, 0.0, 1.0, 5.0],
        [-0.1, 0.0, 0.5, 2.0, 0.3, 0.1, -1.0, 5.0],
    ];
    let rows = run("verify_material_hit", &rays, rays.len() * 16)?;
    for (ray, q) in rays.iter().zip(rows.chunks_exact(16)) {
        let length = f64::from(ray[4])
            .hypot(f64::from(ray[5]))
            .hypot(f64::from(ray[6]));
        let uv = std::array::from_fn(|axis| {
            (f64::from(ray[axis + 4]) / length)
                .mul_add(f64::from(q[2]), f64::from(ray[axis]))
                .mul_add(0.5, 0.5)
        });
        let source = crate::heightfield::LEAF.uv(uv)?;
        let covered = crate::heightfield::LEAF.uv([f64::from(q[8]), f64::from(q[9])])?;
        let incidence = f64::from(ray[6]) / length;
        let expected = f64::from(q[2]) + source.height / incidence;
        assert!(
            q[0] > 0.5 && q[11] > 0.5 && covered.coverage >= 127.5,
            "{q:?}"
        );
        assert!((f64::from(q[1]) - expected).abs() < 5e-5, "{q:?}");
    }
    Ok(())
}

#[test]
fn direct_texh_leaves_misses_alone_and_rejects_an_uncovered_or_backward_candidate() -> TestResult {
    let rays = [[1.1, 0.0, 1.0, 2.0, 0.0, 0.0, -1.0, 5.0]];
    let q = run("verify_material_hit", &rays, 16)?;
    assert!(q[11] < 0.5 && q[0].to_bits() == q[15].to_bits(), "{q:?}");
    assert_eq!(q[1].to_bits(), q[2].to_bits());
    for (coverage, origin) in [([255, 0, 0, 0], 0.3), ([255; 4], 0.01)] {
        let bytes = data([255; 4], coverage);
        let field = Field::new(&bytes, 2, &[0.125, 0.0, 0.0, 0.0], [-1.0; 2])?;
        let q = run_field(
            "verify_material_hit",
            &[[0.0, 0.0, origin, 2.0, 0.0, 0.0, -1.0, 5.0]],
            16,
            field,
        )?;
        assert!(
            q[11] > 0.5 && q[0] < 0.5 && q[3].to_bits() == 0.0_f32.to_bits(),
            "{q:?}"
        );
    }
    Ok(())
}

#[test]
fn direct_texh_fades_grazing_offsets_instead_of_searching() -> TestResult {
    let bytes = data([160; 4], [255; 4]);
    let field = Field::new(&bytes, 2, &[255.0 / 1024.0, 0.0, 0.0, 0.0], [0.0; 2])?;
    let q = run_field(
        "verify_material_hit",
        &[[0.2, 0.1, 0.25, 2.0, 1.0, -0.0001, 0.0, 3.0]],
        16,
        field,
    )?;
    let expected = q[10] * (-0.0001 / 0.0025);
    assert!(q[0] > 0.5 && q.iter().all(|v| v.is_finite()), "{q:?}");
    assert!((q[1] - q[2] - expected).abs() < 0.0001, "{q:?}");
    Ok(())
}

/// Axis rays at signed gap g from a unit sphere (inside: chord depth -g), lowest at t*; ray[7]: material.
fn grazing_rays(gaps: &[f32], at: f32, material: f32) -> Vec<[f32; 8]> {
    let mut rays = Vec::new();
    for i in 0..48_u8 {
        let (sin, cos) = (0.29 * f32::from(i)).sin_cos();
        let axis = usize::from(i % 3);
        for g in gaps {
            let mut ray = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, material];
            (ray[axis], ray[4 + axis]) = (-at, 1.0);
            ray[(axis + 1) % 3] = (1.0 + g) * cos;
            ray[(axis + 2) % 3] = (1.0 + g) * sin;
            rays.push(ray);
        }
    }
    rays
}

/// The user's limb camera, `distance` off the limb point of a 0.42 m sphere at the origin, turned by yaw/pitch: per
/// screen row, `count` rays `step` pixels apart from `inside` pixels inside the carrier silhouette outwards.
fn limb_rays(view: [f32; 3], inside: f32, step: f32, count: u16, material: f32) -> Vec<[f32; 8]> {
    let [yaw, pitch, distance] = view;
    let forward = [
        -pitch.cos() * yaw.sin(),
        -pitch.sin(),
        -pitch.cos() * yaw.cos(),
    ];
    let right = [yaw.cos(), 0.0, -yaw.sin()];
    let up = [0, 1, 2].map(|k| {
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        right[i].mul_add(forward[j], -(right[j] * forward[i]))
    });
    let origin = [
        distance.mul_add(-forward[0], 0.42),
        -distance * forward[1],
        -distance * forward[2],
    ];
    let ray = |sx: f32, sy: f32| {
        [0, 1, 2].map(|k| 1.8_f32.mul_add(forward[k], sx.mul_add(right[k], sy * up[k])))
    };
    // Closest approach to the centre.
    let miss = |d: [f32; 3]| {
        let along =
            (0..3).map(|k| origin[k] * d[k]).sum::<f32>() / d.iter().map(|v| v * v).sum::<f32>();
        (0..3)
            .map(|k| along.mul_add(-d[k], origin[k]).powi(2))
            .sum::<f32>()
            .sqrt()
    };
    let mut rays = Vec::new();
    for row in 0..8_u8 {
        let sy = f32::from(row).mul_add(0.24, -0.84);
        let (mut inner, mut outer) = (-1.6_f32, 1.6_f32);
        for _ in 0..40 {
            let mid = 0.5 * (inner + outer);
            if miss(ray(mid, sy)) < 0.42 {
                inner = mid;
            } else {
                outer = mid;
            }
        }
        for i in 0..count {
            let d = ray(
                f32::from(i)
                    .mul_add(step, -inside)
                    .mul_add(2.0 / 791.0, inner),
                sy,
            );
            rays.push([
                origin[0], origin[1], origin[2], 0.42, d[0], d[1], d[2], material,
            ]);
        }
    }
    rays
}

/// Per ray: carrier hit, then the direct crossing t with its distances from the ray point there (world, local) and the
/// reference-march t, world metres (None: miss).
type Crossing = (bool, Option<(f64, f64, f64, f64, f64)>, Option<f64>);
fn crossings(rays: &[[f32; 8]]) -> Result<Vec<Crossing>, Box<dyn std::error::Error>> {
    let q = run("verify_texh_march", rays, rays.len() * 16)?;
    if q.iter().any(|v| !v.is_finite()) {
        return Err("reference march output is not finite".into());
    }
    Ok(q.chunks_exact(16)
        .zip(rays)
        .map(|(row, ray)| {
            let length = f64::from(ray[4])
                .hypot(f64::from(ray[5]))
                .hypot(f64::from(ray[6]));
            let off = |t: f32, p: &[f32]| {
                (0..3)
                    .map(|k| {
                        (f64::from(ray[4 + k]) / length).mul_add(f64::from(t), f64::from(ray[k]))
                            - f64::from(p[k])
                    })
                    .fold(0.0, f64::hypot)
            };
            // Direct hit: t, world and local distance off its ray, shading footprint, normal·carrier normal.
            let direct = (row[3] > 0.5).then(|| {
                (
                    f64::from(row[4]),
                    off(row[4], &row[8..11]),
                    off(row[4], &row[12..15]),
                    f64::from(row[6]),
                    f64::from(row[7]),
                )
            });
            (
                row[0] > 0.5,
                direct,
                (row[5] >= 0.0).then(|| f64::from(row[5])),
            )
        })
        .collect())
}

/// Direct texh versus the reference march: agreements, holes (march hits missed), gap hits, chord misses, sorted
/// crossing t errors and the largest distance of a direct crossing from its ray.
struct Tally {
    agree: usize,
    holes: usize,
    gap_hits: usize,
    chord_misses: usize,
    error: Vec<f64>,
    off_ray: f64,
}
fn tally(rays: &[[f32; 8]]) -> Result<Tally, Box<dyn std::error::Error>> {
    let mut tally = Tally {
        agree: 0,
        holes: 0,
        gap_hits: 0,
        chord_misses: 0,
        error: Vec::new(),
        off_ray: 0.0,
    };
    for (base, direct, marched) in crossings(rays)? {
        tally.agree += usize::from(direct.is_some() == marched.is_some());
        tally.holes += usize::from(direct.is_none() && marched.is_some());
        tally.gap_hits += usize::from(direct.is_some() && !base);
        tally.chord_misses += usize::from(direct.is_none() && base);
        if let Some((t, world, local, ..)) = direct {
            tally.off_ray = tally.off_ray.max(world).max(local);
            if let Some(m) = marched {
                tally.error.push((t - m).abs());
            }
        }
    }
    tally.error.sort_by(f64::total_cmp);
    Ok(tally)
}

#[test]
fn silhouette_rays_meet_relief_like_the_reference_march() -> TestResult {
    // Steel relief rises above its carrier, carved brick sinks below it; rays just outside and inside both.
    let mut rays = grazing_rays(&[1e-6, 5e-7, -5e-7, -2e-6], 0.2, 1.0);
    rays.extend(grazing_rays(&[1e-4, -5e-4, -2e-3, -8e-3], 0.2, 0.0));
    let Tally {
        agree,
        holes,
        gap_hits,
        chord_misses,
        error,
        off_ray,
    } = tally(&rays)?;
    let (median, tail) = (error[error.len() / 2], error[error.len() * 9 / 10]);
    assert!(
        holes == 0 && agree * 10 >= rays.len() * 9 && gap_hits >= 8 && chord_misses >= 8,
        "holes {holes}, agree {agree}/{}, gap hits {gap_hits}, chord misses {chord_misses}",
        rays.len()
    );
    assert!(
        median < 1e-4 && tail < 2e-3 && off_ray < 1e-6,
        "crossings stray from the march: t median {median} m, p90 {tail} m, {off_ray} m off their rays"
    );
    Ok(())
}

#[test]
fn close_brick_limb_rays_meet_relief_like_the_reference_march() -> TestResult {
    // The user's limb views, 40 px inside their carrier silhouette to 8 px out, versus the whole-chord march: holes
    // are grazes no lookup samples; extras lie within the pixel-cone margin; walls re-measured where rays land keep t
    // within 0.75 mm (median) and 5 mm (p90).
    for view in [
        [0.0, 0.0, 0.06],
        [0.0, 0.0, 0.02],
        [0.0, 0.0, 0.2],
        [0.0, 0.35, 0.06],
        [0.25, 0.0, 0.06],
    ] {
        let rays = limb_rays(view, 40.0, 1.0, 48, 0.0);
        let Tally {
            agree,
            holes,
            chord_misses,
            error,
            off_ray,
            ..
        } = tally(&rays)?;
        let (median, tail) = (error[error.len() / 2], error[error.len() * 9 / 10]);
        assert!(
            holes * 40 <= rays.len() && agree * 25 >= rays.len() * 24 && chord_misses >= 8,
            "{view:?}: holes {holes}, agree {agree}/{}, chord misses {chord_misses}",
            rays.len()
        );
        assert!(
            median < 7.5e-4 && tail < 5e-3 && off_ray < 1e-6,
            "{view:?}: t median {median} m, p90 {tail} m, {off_ray} m off their rays"
        );
    }
    Ok(())
}

#[test]
fn relief_depth_is_continuous_where_carrier_hits_turn_into_gaps() -> TestResult {
    // 1/16-pixel steps across the limb views' carrier silhouette, steel rising above it and brick carved below: no
    // march hit is missed, every crossing lies on its ray with a bounded shading footprint, and t, footprint and
    // normal step from the last carrier hit to the first gap like neighbours: t like the march's, within its
    // 1/480-chord step.
    let mut seams = 0;
    for (view, material) in [
        ([0.0, 0.0, 0.06], 1.0),
        ([0.3, 0.0, 0.06], 1.0),
        ([0.0, 0.3, 0.06], 1.0),
        ([0.2, 0.2, 0.06], 1.0),
        ([0.0, 0.0, 0.06], 0.0),
        ([0.3, 0.0, 0.06], 0.0),
    ] {
        for row in crossings(&limb_rays(view, 2.0, 1.0 / 16.0, 64, material))?.chunks_exact(64) {
            for (_, direct, marched) in row {
                assert!(
                    direct.is_some() || marched.is_none(),
                    "{view:?} {material}: hole"
                );
                assert!(
                    direct.is_none_or(|(_, world, local, footprint, _)| world.max(local) < 1e-6
                        && footprint > 0.0
                        && footprint < 0.05),
                    "{view:?} {material}: crossing off its ray or unbounded footprint: {direct:?}"
                );
            }
            for pair in row.windows(2) {
                if let [
                    (a, Some((ta, _, _, fa, na)), Some(ma)),
                    (b, Some((tb, _, _, fb, nb)), Some(mb)),
                ] = pair
                    && a != b
                {
                    seams += 1;
                    assert!(
                        ((tb - ta) - (mb - ma)).abs() < 5e-5
                            && (fb / fa).ln().abs() < 0.5
                            && (nb - na).abs() < 0.05,
                        "{view:?} {material}: seam steps t {} vs {}, footprint {fa} → {fb}, normal {na} → {nb}",
                        tb - ta,
                        mb - ma
                    );
                }
            }
        }
    }
    assert!(
        seams >= 2,
        "only {seams} relief seams across the carrier silhouette"
    );
    Ok(())
}

#[test]
fn texh_ray_map_and_landing_are_continuous() -> TestResult {
    // Synthetic rays o=(g,c,k,depth), d=(plateau,margin,z,±wall: rising when positive): offset to z, landing, met,
    // lowest.
    let mut rays = Vec::new();
    for c in [-0.2_f32, -0.04, -0.01, 0.0] {
        for dz in [-0.01_f32, 0.001] {
            for k in [0.0_f32, 1e-7, 1.0] {
                rays.push([0.0, c, k, 0.0, 0.0, 0.0, dz, 0.0]);
            }
        }
    }
    // Gaps at their closest approach: slopes ±1e-6 keep the entry root.
    for c in [1e-6_f32, -1e-6] {
        rays.push([0.0, c, 1.0, 0.0, 0.0, 0.0, 0.001, 0.0]);
    }
    // Through depth = lowest (-2e-4) with bottom's plateau within the margin, then beyond it.
    for plateau in [-2.5e-4_f32, -3.5e-4] {
        for i in 0..41_u8 {
            let depth = f32::from(i).mul_add(-1e-6, -1.8e-4);
            rays.push([0.0, -0.02, 1.0, depth, plateau, 1e-4, 0.0, 0.0]);
        }
    }
    let q = run("verify_texh_land", &rays, rays.len() * 16)?;
    let rows: Vec<&[f32]> = q.chunks_exact(16).collect();
    for (row, ray) in rows.iter().zip(&rays).take(24) {
        let (c, k, dz, tau) = (ray[1], ray[2], ray[6], row[0]);
        assert!(tau.is_finite(), "c {c} k {k} dz {dz}: {tau}");
        if k == 0.0 {
            // Flat carriers keep the faded step; c=0 runs parallel and stays put.
            assert!(
                (tau - dz * c / c.mul_add(c, 0.0).max(0.0025)).abs() <= 1e-6,
                "flat c {c} dz {dz}: {tau}"
            );
        }
    }
    for chunk in rows.chunks_exact(3).take(8) {
        // The curved formula meets the flat one as k → 0 (parallel rays, c=0, like √k).
        assert!(
            (chunk[1][0] - chunk[0][0]).abs() <= 2e-3 * chunk[0][0].abs().max(0.1),
            "k→0: {} vs {}",
            chunk[1][0],
            chunk[0][0]
        );
    }
    let tangent = rows[23][0];
    assert!(
        (tangent + 0.002_f32.sqrt()).abs() < 1e-6,
        "tangent gap entry {tangent}"
    );
    for row in &rows[24..26] {
        assert!(
            (row[0] + 0.002_f32.sqrt()).abs() < 1e-5,
            "near-zero slope flips the entry root: {}",
            row[0]
        );
    }
    for (row, ray) in rows[26..].iter().zip(&rays[26..]) {
        let (depth, plateau, lowest, vertex) = (ray[3], ray[4], row[3], 0.02_f32);
        let reach = (2.0 * (depth - lowest)).max(0.0).sqrt();
        assert!(
            (row[1] - vertex).abs() <= reach + 1e-6,
            "depth {depth}: landing {} leaves the lowest point",
            row[1]
        );
        assert!(
            (row[2] > 0.5) == (depth.max(plateau) + 1e-4 > lowest),
            "depth {depth}, plateau {plateau}: met {}",
            row[2]
        );
    }
    // Sinking the wall depth through the lowest point, a rising far wall (offset 0.05) takes over the landing within
    // two margins without a jump; with none, relief stops being met one margin under the lowest point.
    let mut sweep = Vec::new();
    for wall in [0.05_f32, -0.05] {
        for i in 0..401_u16 {
            let depth = f32::from(i).mul_add(-1e-6, -1.8e-4);
            sweep.push([0.0, -0.02, 1.0, depth, -1.0, 1e-4, 0.0, wall]);
        }
    }
    let q = run("verify_texh_land", &sweep, sweep.len() * 16)?;
    for (rows, rise) in q.chunks_exact(16 * 401).zip([true, false]) {
        let rows: Vec<&[f32]> = rows.chunks_exact(16).collect();
        for pair in rows.windows(2) {
            assert!(
                (0.0..2e-3).contains(&(pair[1][1] - pair[0][1])),
                "rise {rise}: landing steps {} → {}",
                pair[0][1],
                pair[1][1]
            );
        }
        for (row, ray) in rows.iter().zip(&sweep) {
            let sink = (row[3] - ray[3]) / 1e-4;
            assert!(
                (row[2] > 0.5) == (rise || sink < 1.0),
                "rise {rise}, sink {sink}: met {}",
                row[2]
            );
            if sink >= 2.0 && rise {
                assert!((row[1] - 0.05).abs() < 1e-6, "far wall landing {}", row[1]);
            }
        }
    }
    Ok(())
}

#[test]
fn texh_ray_map_is_continuous_across_tangency_and_curvature() -> TestResult {
    // Offsets to heights above and below the anchor, swept in quarter steps through c=0 at curvatures around the flat
    // fade's .005 threshold, and through that threshold at slopes around zero: finite, and every step either changes by
    // at most 10⁴ per unit swept or carries at most 70 % of its four-quarter variation (square-root kinks carry half),
    // so a root flip at c=0 or k=.005 (over 10 % of the offset, in one quarter) fails both. The footprint slope there
    // stays floored at .01 for every curvature.
    let mut c_sweeps = Vec::new();
    let mut k_sweeps = Vec::new();
    for z in [0.004_f32, 0.001, -0.001, -0.02] {
        for k in [0.0_f32, 1e-4, 0.004, 0.004_999, 0.005, 0.005_001, 0.02, 1.0] {
            let step = (2.0 * k * z.abs()).sqrt().max(1e-3) / 640.0;
            c_sweeps.push((
                (-960_i16..=960)
                    .map(|i| [0.0, f32::from(i) * step, k, 0.0, 0.0, 0.0, z, 0.0])
                    .collect(),
                step,
            ));
        }
        for c in [-0.01_f32, -1e-6, 0.0, 1e-6, 0.01] {
            let sweep = (0_u16..=800).map(|i| {
                [
                    0.0,
                    c,
                    f32::from(i).mul_add(2.5e-6, 0.004),
                    0.0,
                    0.0,
                    0.0,
                    z,
                    0.0,
                ]
            });
            k_sweeps.push((sweep.collect(), 2.5e-6));
        }
    }
    for sweeps in [c_sweeps, k_sweeps] {
        let rays: Vec<[f32; 8]> = sweeps
            .iter()
            .flat_map(|(sweep, _): &(Vec<[f32; 8]>, f32)| sweep.clone())
            .collect();
        let q = run("verify_texh_land", &rays, rays.len() * 16)?;
        assert!(
            q.chunks_exact(16)
                .all(|row| row[4] >= 0.01 && row[4].is_finite()),
            "footprint slope unfloored"
        );
        let mut offsets = q.chunks_exact(16).map(|row| row[0]);
        for (sweep, step) in &sweeps {
            let tau: Vec<f32> = offsets.by_ref().take(sweep.len()).collect();
            let tol = 1e-6 * tau.iter().fold(1.0_f32, |m, t| m.max(t.abs()));
            for (j, quarters) in tau.windows(5).step_by(4).enumerate() {
                let (most, total) = quarters
                    .windows(2)
                    .map(|p| (p[1] - p[0]).abs())
                    .fold((0.0_f32, 0.0_f32), |(m, s), d| (m.max(d), s + d));
                assert!(
                    quarters.iter().all(|t| t.is_finite())
                        && (most <= 1e4f32.mul_add(*step, tol)
                            || most <= 0.7f32.mul_add(total, tol)),
                    "offsets {quarters:?} jump from {:?}",
                    sweep[4 * j]
                );
            }
        }
    }
    Ok(())
}

#[test]
fn grazing_footprints_stay_bounded_on_flat_carriers() -> TestResult {
    // Brick plane rays from 1 mm up at slopes down to 1e-5: the shading footprint follows the ray's slope floored
    // at .01 (at most 1/.01 of the pixel cone), like curved carriers, and changes smoothly with the slope.
    let slopes = [0.05_f32, 0.02, 0.01, 0.005, 0.002, 1e-3, 1e-4, 1e-5];
    let rays: Vec<[f32; 8]> = slopes
        .iter()
        .map(|&c| {
            [
                0.0,
                0.001,
                0.0,
                1.0,
                0.0,
                -c,
                c.mul_add(-c, 1.0).sqrt(),
                3.0,
            ]
        })
        .collect();
    let q = run("verify_texh_footprint", &rays, rays.len() * 16)?;
    let rows: Vec<&[f32]> = q.chunks_exact(16).collect();
    for (row, c) in rows.iter().zip(slopes) {
        let cone = 0.001 * row[1].max(row[2]) / c.max(0.01);
        assert!(
            row[0] > 0.5 && row[3].is_finite() && row[3] <= 4.0 * cone,
            "slope {c}: footprint {} vs cone {cone} ({row:?})",
            row[3]
        );
    }
    Ok(())
}

#[test]
fn relief_stays_finite_at_normal_incidence_and_with_relief_off() -> TestResult {
    // Radial rays onto the brick sphere: q and bottom coincide, so walls lie beyond a zero-length descent; the direct
    // landing is finite and meets the march. With relief off, margins vanish and nothing overflows either.
    let rays: Vec<[f32; 8]> = (0..16_u8)
        .map(|i| {
            let (a, b) = (f32::from(i) * 0.39, f32::from(i % 4) * 0.21 - 0.3);
            let n = [a.cos() * b.cos(), b.sin(), a.sin() * b.cos()];
            [
                n[0] * 0.5,
                n[1] * 0.5,
                n[2] * 0.5,
                0.42,
                -n[0],
                -n[1],
                -n[2],
                0.0,
            ]
        })
        .collect();
    for (base, direct, marched) in crossings(&rays)? {
        let (t, ..) = direct.ok_or("radial ray missed")?;
        assert!(
            base && marched.is_some_and(|m| (t - m).abs() < 2e-5),
            "radial landing {t} vs march {marched:?}"
        );
    }
    let off = run("verify_texh_flat", &rays, rays.len() * 16)?;
    assert!(off.iter().all(|v| v.is_finite()), "relief off: {off:?}");
    Ok(())
}

#[test]
fn flat_carriers_and_texh_off_add_no_silhouettes() -> TestResult {
    // Plane rays leave it from inside its steel relief: they meet it only where they start. Finite-plane rays pass
    // its edge: relief reaching their gap lies off the plane, so they keep missing.
    let mut flat = Vec::new();
    for x in [-0.35_f32, -0.25, -0.15, -0.05, 0.05, 0.15, 0.25, 0.35] {
        flat.push([x, 2e-7, 0.2, 0.0, 0.6, 0.8, 0.0, 3.0]);
        flat.push([1.000_000_2, x, 1.0, 0.0, 0.0, 0.0, -1.0, 5.0]);
    }
    let q = run("verify_material_hit_full", &flat, flat.len() * 16)?;
    assert!(
        q.chunks_exact(32).all(|pair| {
            let kept = |row: &[f32]| row[0] < 0.5 && row[1].to_bits() == row[2].to_bits();
            (kept(&pair[..16]) || pair[1] < 1e-5) && kept(&pair[16..])
        }),
        "flat carrier grazed: {q:?}"
    );
    assert!(
        q.chunks_exact(16).any(|row| row[10] > 1e-6),
        "flat relief never reached its gap"
    );
    let steel = grazing_rays(&[5e-7], 0.1, 1.0);
    let on = run("verify_texh_borrow", &steel, steel.len() * 16)?;
    let off = run("verify_texh_flat", &steel, steel.len() * 16)?;
    assert!(
        on.chunks_exact(16).any(|row| row[0] > 0.5) && off.chunks_exact(16).all(|row| row[0] < 0.5),
        "Texh toggle ignored relief gaps"
    );
    Ok(())
}
