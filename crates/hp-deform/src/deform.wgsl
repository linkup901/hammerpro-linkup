// CSEET Deform mode: the WGSL twin of crates/hp-deform/src/math.rs (per-axis scale, taper, twist, bend
// with straight carry-over beyond the limits, normals by the inverse-transpose Jacobian).
// Keep both in step: hp-render's deform test runs this on the GPU against the Rust code.
//
// Block (4 x vec4, packed by DeformParams::gpu): d0 = (flags bits, lo, hi, bend radians),
// d1 = (scale a, scale b, scale c, taper), d2 = (center xyz, twist radians in the frame's handedness),
// d3 = (twist pivot b, twist pivot c, 0, 0) in frame coordinates before scale and taper.
// flags: bit 0 on, bits 1-2 axis a, bits 3-4 bend axis b, bit 5 bend toward -b.

struct DeformResult {
    pos: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec3<f32>,
};

fn deform_cof(m: mat3x3<f32>) -> mat3x3<f32> {
    return mat3x3<f32>(cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1]));
}

fn deform_to_frame(v: vec3<f32>, a: u32, b: u32, c: u32, s: f32) -> vec3<f32> {
    return vec3<f32>(v[a], v[b] * s, v[c]);
}

fn deform_from_frame(q: vec3<f32>, a: u32, b: u32, c: u32, s: f32) -> vec3<f32> {
    var v = vec3<f32>(0.0);
    v[a] = q.x;
    v[b] = q.y * s;
    v[c] = q.z;
    return v;
}

fn deform_arc_ratios(th: f32, sn: f32, cs: f32) -> vec2<f32> {
    if abs(th) < 1e-3 {
        let t2 = th * th;
        return vec2<f32>(1.0 - t2 / 6.0, th * 0.5 * (1.0 - t2 / 12.0));
    }
    return vec2<f32>(sn / th, (1.0 - cs) / th);
}

fn deform_apply(d0: vec4<f32>, d1: vec4<f32>, d2: vec4<f32>, d3: vec4<f32>, p: vec3<f32>, n: vec3<f32>, t: vec3<f32>) -> DeformResult {
    var r: DeformResult;
    r.pos = p;
    r.normal = n;
    r.tangent = t;
    let flags = bitcast<u32>(d0.x);
    if (flags & 1u) == 0u {
        return r;
    }
    let a = (flags >> 1u) & 3u;
    let b = (flags >> 3u) & 3u;
    if a > 2u || b > 2u || a == b {
        return r;
    }
    let c = 3u - a - b;
    let s = select(1.0, -1.0, (flags & 32u) != 0u);
    let scale = d1.xyz;
    let taper = d1.w;
    let lo = d0.y * scale.x;
    let hi = d0.z * scale.x;
    let theta = d0.w;
    let center = d2.xyz;
    let q = deform_to_frame(p - center, a, b, c, s);
    let x = q.x * scale.x;
    let y0 = q.y * scale.y;
    let z0 = q.z * scale.z;
    let len = max(hi - lo, 1e-9);
    let u = clamp((x - lo) / len, 0.0, 1.0);
    let k = 1.0 + taper * u;
    let inside = x > lo && x < hi;
    let dk = select(0.0, taper / len, inside);
    var y = y0 * k;
    var z = z0 * k;
    let js = mat3x3<f32>(vec3<f32>(scale.x, 0.0, 0.0), vec3<f32>(0.0, scale.y, 0.0), vec3<f32>(0.0, 0.0, scale.z));
    let jt = mat3x3<f32>(vec3<f32>(1.0, dk * y0, dk * z0), vec3<f32>(0.0, k, 0.0), vec3<f32>(0.0, 0.0, k));
    var j = jt * js;
    let twist = d2.w;
    if abs(twist) > 1e-6 {
        let py = d3.x * scale.y * k;
        let pz = d3.y * scale.z * k;
        let dpy = d3.x * scale.y * dk;
        let dpz = d3.y * scale.z * dk;
        let phi = twist * u;
        let dphi = select(0.0, twist / len, inside);
        let sp = sin(phi);
        let cp = cos(phi);
        let yr = cp * (y - py) - sp * (z - pz);
        let zr = sp * (y - py) + cp * (z - pz);
        let jw = mat3x3<f32>(
            vec3<f32>(1.0, dpy * (1.0 - cp) + sp * dpz - dphi * zr, dpz * (1.0 - cp) - sp * dpy + dphi * yr),
            vec3<f32>(0.0, cp, sp),
            vec3<f32>(0.0, -sp, cp),
        );
        j = jw * j;
        y = py + yr;
        z = pz + zr;
    }
    var o = vec3<f32>(x, y, z);
    if abs(theta) > 1e-6 {
        let sg = sign(theta);
        y = y * sg;
        let kappa = abs(theta) / len;
        let xc = clamp(x, lo, hi);
        let cut = x - xc;
        let th = (xc - lo) * kappa;
        let sn = sin(th);
        let cs = cos(th);
        let h = xc - lo;
        let ratios = deform_arc_ratios(th, sn, cs);
        let xo = lo + h * ratios.x - sn * y + cs * cut;
        let yo = h * ratios.y + cs * y + sn * cut;
        let st = select(1.0, 1.0 - kappa * y, inside);
        let jb = mat3x3<f32>(vec3<f32>(cs * st, sn * st, 0.0), vec3<f32>(-sn, cs, 0.0), vec3<f32>(0.0, 0.0, 1.0));
        let m = mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, sg, 0.0), vec3<f32>(0.0, 0.0, 1.0));
        j = m * jb * m * j;
        o = vec3<f32>(xo, yo * sg, z);
    }
    let det = determinant(j);
    let nf = deform_cof(j) * deform_to_frame(n, a, b, c, s) * select(1.0, -1.0, det < 0.0);
    let tf = j * deform_to_frame(t, a, b, c, s);
    r.pos = center + deform_from_frame(o, a, b, c, s);
    let n2 = deform_from_frame(nf, a, b, c, s);
    let t2 = deform_from_frame(tf, a, b, c, s);
    r.normal = select(n, normalize(n2), dot(n2, n2) > 1e-20);
    r.tangent = select(t, normalize(t2), dot(t2, t2) > 1e-20);
    return r;
}
