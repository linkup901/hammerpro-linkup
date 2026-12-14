// CSEET Deform mode: per-instance deform blocks (Renderer::set_model_deforms). The index sits in the
// upper 16 bits of the instance's cube field (0 = no deform); block k uses vec4s (k - 1) * 4 .. + 3.
// deform_apply comes from crates/hp-deform/src/deform.wgsl (the WGSL twin of hp_deform::math).
@group(0) @binding(24) var<storage, read> deform_blocks: array<vec4<f32>>;

fn instance_deform(cube: u32, p: vec3<f32>, n: vec3<f32>, t: vec3<f32>) -> DeformResult {
    let k = cube >> 16u;
    let base = (max(k, 1u) - 1u) * 4u;
    if k == 0u || base + 3u >= arrayLength(&deform_blocks) {
        var r: DeformResult;
        r.pos = p;
        r.normal = n;
        r.tangent = t;
        return r;
    }
    return deform_apply(deform_blocks[base], deform_blocks[base + 1u], deform_blocks[base + 2u], deform_blocks[base + 3u], p, n, t);
}
