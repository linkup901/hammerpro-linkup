override ALPHA_TEST: bool = false;
override BLEND_MODE: u32 = 0u;
override TINT_FILTER: u32 = 0u;
override TINT_OPACITY: bool = false;
override SELECTED_ONLY: bool = false;
override WIRE_RGB: u32 = 0u;
override WIRE_SET: u32 = 0u;
override ENTITY_ONLY: bool = false;

struct VsOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) state: vec3<u32>,
    @location(4) tint: vec4<f32>,
    @location(5) alpha: f32,
    @location(6) fade: f32,
    @location(7) blend: vec4<f32>,
    @location(9) baked: vec4<f32>,
    @location(10) @interpolate(flat) light_rec: u32,
    @location(11) static_light: vec4<f32>,
    @location(12) tangent: vec4<f32>,
    @location(13) @interpolate(flat) cube: u32,
};

fn unpack_normal(p: u32) -> vec3<f32> {
    return unpack4x8snorm(p).xyz;
}

fn unpack_alpha(p: u32) -> f32 {
    return f32(p >> 24u) / 255.0;
}

fn tint_kept(alpha: f32) -> bool {
    if TINT_FILTER == 1u {
        return alpha >= 0.999;
    }
    if TINT_FILTER == 2u {
        return alpha < 0.999;
    }
    return true;
}

@vertex
fn vs_chunk(
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) nrm_alpha: u32,
    @location(3) slot: u32,
    @location(13) blend: u32,
    @location(14) cube: u32,
) -> VsOut {
    let st = object_state(slot);
    let tint = unpack_srgba(st.tint);
    var out: VsOut;
    out.blend = unpack_blend_layers(blend);
    out.world = pos;
    out.normal = unpack_normal(nrm_alpha);
    out.uv = uv;
    out.state = vec3<u32>(st.flags, state_color(st), 0u);
    out.tint = tint;
    out.alpha = unpack_alpha(nrm_alpha);
    out.fade = 1.0;
    out.baked = vec4<f32>(0.0);
    out.light_rec = NO_MODEL_LIGHT;
    out.static_light = vec4<f32>(0.0);
    out.tangent = vec4<f32>(0.0);
    out.cube = cube & 0xffffu;
    let unselected = SELECTED_ONLY && (st.flags & F_SELECTED) == 0u;
    let not_entity = ENTITY_ONLY && (st.flags & F_BRUSH_ENTITY) == 0u;
    let compiled = (view.opts.x & OPT_COMPILED_LIGHT) != 0u && (st.flags & F_COMPILED_LIGHT) != 0u
        && (BLEND_MODE == 1u || BLEND_MODE == 2u);
    if hidden_in_view(st.flags) || !tint_kept(tint.a) || unselected || not_entity || compiled {
        out.clip = COLLAPSED;
    } else {
        out.clip = view.view_proj * vec4<f32>(pos, 1.0);
    }
    return out;
}

@vertex
fn vs_model(
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) nrm_alpha: u32,
    @location(13) lod_range: vec2<u32>,
    @location(3) cube: u32,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) tint: vec4<f32>,
    @location(10) slot: u32,
    @location(12) fade: vec2<f32>,
    @location(14) light: u32,
    @location(15) tangent: vec4<f32>,
    @builtin(vertex_index) vertex: u32,
) -> VsOut {
    let m = mat4x4<f32>(m0, m1, m2, m3);
    let st = object_state(slot);
    let dfm = instance_deform(cube, pos, unpack_normal(nrm_alpha), tangent.xyz);
    let world = m * vec4<f32>(dfm.pos, 1.0);
    var out: VsOut;
    out.world = world.xyz;
    out.normal = (m * vec4<f32>(dfm.normal, 0.0)).xyz;
    out.baked = model_light(light, vertex, world.xyz, out.normal);
    out.light_rec = light;
    out.static_light = model_static_light(light, vertex);
    out.tangent = vec4<f32>((m * vec4<f32>(dfm.tangent, 0.0)).xyz, select(1.0, -1.0, tangent.w < 0.0));
    out.uv = uv;
    out.cube = cube & 0xffffu;
    out.state = vec3<u32>(st.flags, state_color(st), 1u);
    let origin = m3.xyz;
    let detail = detail_fade(origin, fade);
    out.tint = vec4<f32>(srgb_to_linear(tint.rgb), tint.a * detail);
    out.alpha = unpack_alpha(nrm_alpha);
    let far = view.sky.w > 0.0 && !is_ortho() && distance(origin, view.eye.xyz) > view.sky.w;
    out.fade = model_fade(origin, fade);
    let unselected = SELECTED_ONLY && (st.flags & F_SELECTED) == 0u;
    let lo = bitcast<f32>(lod_range.x);
    let hi = bitcast<f32>(lod_range.y);
    let ranked = hi > lo;
    let lods_on = (view.opts.x & OPT_MODEL_LODS) != 0u && (view.opts.x & OPT_SHADOW_PASS) == 0u;
    let metric = lod_metric(origin);
    let lod_skip = ranked && select(lo >= 0.0, metric < lo || metric >= hi, lods_on);
    if hidden_in_view(st.flags) || !tint_kept(out.tint.a) || far || out.fade <= 0.0 || detail <= 0.0 || unselected
        || lod_skip {
        out.clip = COLLAPSED;
    } else {
        out.clip = view.view_proj * world;
    }
    return out;
}

const MODEL_LIGHT_VEC4: u32 = 28u;
const NO_MODEL_LIGHT: u32 = 0xffffffffu;

fn model_record(light: u32) -> u32 {
    let base = light * MODEL_LIGHT_VEC4;
    if light == NO_MODEL_LIGHT || base + MODEL_LIGHT_VEC4 > arrayLength(&model_lights) {
        return NO_MODEL_LIGHT;
    }
    return base;
}

fn model_sample_origin(light: u32, world: vec3<f32>) -> vec3<f32> {
    let base = model_record(light);
    if base == NO_MODEL_LIGHT {
        return world;
    }
    let origin = model_lights[base + 7u];
    return select(world, origin.xyz, origin.w > 0.5);
}

fn model_vertex_color(base: u32, vertex: u32) -> vec4<f32> {
    let head = model_lights[base + 6u];
    let offset = u32(head.x);
    let count = u32(head.y);
    if vertex < count && offset + vertex < arrayLength(&model_colors) {
        let c = model_colors[offset + vertex];
        let bgr = vec3<f32>(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u)) / 255.0;
        return vec4<f32>(pow(bgr.zyx * 2.0, vec3<f32>(2.2)), 1.0);
    }
    return vec4<f32>(0.0);
}

fn model_ambient(base: u32, n: vec3<f32>) -> vec3<f32> {
    let sq = n * n;
    return sq.x * model_lights[base + select(0u, 1u, n.x < 0.0)].rgb
        + sq.y * model_lights[base + select(2u, 3u, n.y < 0.0)].rgb
        + sq.z * model_lights[base + select(4u, 5u, n.z < 0.0)].rgb;
}

fn model_locals(base: u32, world: vec3<f32>, n: vec3<f32>, wrap: bool, limit: u32, sun: vec4<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = min(u32(model_lights[base + 6u].z), limit);
    for (var i = 0u; i < count; i++) {
        let at = base + 8u + i * 5u;
        let p = model_lights[at];
        let d = model_lights[at + 1u];
        let color = model_lights[at + 2u];
        let att = model_lights[at + 3u];
        let cone = model_lights[at + 4u];
        let kind = u32(p.w);
        var to_light = -d.xyz;
        var f = 1.0;
        // Surface emitters also use directional records. Only shadow the sun.
        if kind == 2u && sun.w < 1.0 && dot(d.xyz, sun.xyz) > 0.999 {
            f *= sun.w;
        }
        if kind != 2u {
            let delta = p.xyz - world;
            let dist = max(length(delta), 1.0);
            to_light = delta / dist;
            if d.w > 0.0 && dist > d.w {
                f = 0.0;
            }
            f *= 1.0 / max(att.x + att.y * dist + att.z * dist * dist, 1e-6);
            if kind == 1u {
                let s = dot(-to_light, d.xyz);
                if s <= cone.y {
                    f = 0.0;
                } else if s <= cone.x {
                    var mult = clamp((s - cone.y) / max(cone.x - cone.y, 1e-6), 0.0, 1.0);
                    if cone.z != 0.0 && cone.z != 1.0 {
                        mult = pow(mult, cone.z);
                    }
                    f *= mult;
                }
            }
        }
        sum += color.rgb * (light_style(u32(color.w)) * f * prop_diffuse(dot(n, to_light), wrap));
    }
    return sum;
}

fn model_light(light: u32, vertex: u32, world: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
    if (view.opts.x & (OPT_COMPILED_LIGHT | OPT_MODEL_LIGHT)) == 0u {
        return vec4<f32>(0.0);
    }
    if (view.opts.x & OPT_COMPILED_FULLBRIGHT) != 0u {
        return vec4<f32>(1.0);
    }
    let base = model_record(light);
    if base == NO_MODEL_LIGHT {
        return vec4<f32>(0.0);
    }
    let exposure = bitcast<f32>(view.misc.z);
    let len = length(normal);
    var n = vec3<f32>(0.0, 0.0, 1.0);
    if len > 1e-5 {
        n = normal / len;
    }
    let vc = model_vertex_color(base, vertex);
    var sum = select(model_ambient(base, n), vc.rgb, vc.w > 0.5);
    sum += model_locals(base, world, n, false, 4u, vec4<f32>(1.0));
    return vec4<f32>(sum * exposure, 1.0);
}

fn model_static_light(light: u32, vertex: u32) -> vec4<f32> {
    if (view.opts.x & (OPT_COMPILED_LIGHT | OPT_MODEL_LIGHT)) == 0u || (view.opts.x & OPT_COMPILED_FULLBRIGHT) != 0u {
        return vec4<f32>(0.0);
    }
    let base = model_record(light);
    if base == NO_MODEL_LIGHT {
        return vec4<f32>(0.0);
    }
    return model_vertex_color(base, vertex);
}

fn model_light_px(light: u32, static_light: vec4<f32>, world: vec3<f32>, bn: vec3<f32>, wrap: bool, limit: u32, sun: vec4<f32>) -> vec3<f32> {
    if (view.opts.x & OPT_COMPILED_FULLBRIGHT) != 0u {
        return vec3<f32>(1.0);
    }
    let base = model_record(light);
    if base == NO_MODEL_LIGHT {
        return vec3<f32>(1.0);
    }
    let len = length(bn);
    let n = select(vec3<f32>(0.0, 0.0, 1.0), bn / len, len > 1e-5);
    var sum = select(model_ambient(base, n) * min(len, 1.0), static_light.rgb, static_light.w > 0.5);
    sum += model_locals(base, world, bn, wrap, limit, sun);
    return sum * bitcast<f32>(view.misc.z);
}

fn model_fade(origin: vec3<f32>, fade: vec2<f32>) -> f32 {
    if (view.opts.x & OPT_MODEL_FADE) == 0u || is_ortho() || fade.y <= 0.0 {
        return 1.0;
    }
    let d = distance(origin, view.eye.xyz);
    let start = min(max(fade.x, 0.0), fade.y);
    if d <= start {
        return 1.0;
    }
    return clamp(1.0 - (d - start) / max(fade.y - start, 1.0), 0.0, 1.0);
}

fn detail_fade(origin: vec3<f32>, fade: vec2<f32>) -> f32 {
    if fade.y >= 0.0 || is_ortho() {
        return 1.0;
    }
    let ofs = origin - view.eye.xyz;
    let d2 = dot(ofs, ofs);
    let max2 = fade.y * fade.y;
    let fade2 = min(fade.x * fade.x, max2 - 1.0);
    if d2 >= max2 {
        return 0.0;
    }
    if d2 > fade2 {
        return clamp((max2 - d2) / max(max2 - fade2, 1e-3), 0.0, 1.0);
    }
    return 1.0;
}

fn bayer4(frag: vec2<f32>) -> f32 {
    let x = u32(frag.x) & 3u;
    let y = u32(frag.y) & 3u;
    let m = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    return (f32(m[y * 4u + x]) + 0.5) / 16.0;
}

fn editor_shade(n: vec3<f32>) -> f32 {
    return 0.75 + dot(n, vec3<f32>(0.12, 0.06, 0.25));
}

const TEXTURED_LIGHT: vec3<f32> = vec3<f32>(0.8305, 0.2491, 0.4983);

fn textured_shade(n: vec3<f32>) -> f32 {
    let h = clamp((dot(n, TEXTURED_LIGHT) + length(n)) * 0.5, 0.0, 1.0);
    return pow(0.5 + 0.65 * pow(h, 1.5), 2.2);
}

const EDITOR_RELIEF: f32 = 2.5;

fn editor_relief(v: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    let s = vec3<f32>(v.xy * EDITOR_RELIEF, v.z);
    let sl = length(s);
    return select(v, s * (l / sl), sl > 1e-6);
}

fn controlled_shadow(world: vec3<f32>) -> vec3<f32> {
    if view.control_params.x < 0.5 { return vec3<f32>(1.0); }
    let clip = view.control_vp * vec4<f32>(world, 1.0);
    let position = clip.xyz / clip.w;
    let uv = vec2<f32>(position.x * 0.5 + 0.5, 0.5 - position.y * 0.5);
    if any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) || position.z <= 0.0 || position.z >= 1.0 { return vec3<f32>(1.0); }
    let dimensions = vec2<i32>(textureDimensions(control_map));
    let pixel = vec2<i32>(uv * vec2<f32>(dimensions));
    var amount = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let depth = textureLoad(control_map, clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), dimensions - vec2<i32>(1)), 0, 0);
            let distance = (position.z - depth) * view.control_params.y;
            if distance > view.control_params.w && distance < view.control_params.z {
                amount += 1.0 - smoothstep(view.control_params.z * 0.75, view.control_params.z, distance);
            }
        }
    }
    return mix(vec3<f32>(1.0), srgb_to_linear(view.control_color.rgb), amount / 9.0);
}

struct MeshPixel {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
};

const M_HALF_LAMBERT: u32 = 262144u;
const M_ALPHA_COVERAGE: u32 = 524288u;

@fragment
fn fs_mesh(in: VsOut, @builtin(front_facing) front: bool) -> MeshPixel {
    var mask = 0xffffffffu;
    if view.sky_place.x > 0.0 && bayer4(in.clip.xy) < view.sky_place.x {
        discard;
    }
    let wrap = view.bs2.y != 0u && in.state.z != 0u && (material.flags & M_HALF_LAMBERT) != 0u;
    let uv = in.uv * material.inv_tex_size;
    let bias = view.lit_sampling.x + select(0.0, view.lit_sampling.y, ALPHA_TEST && in.state.z != 0u);
    var albedo = textureSampleBias(tex, samp, base_uv_of(uv), bias);
    var cover = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    if material.has_tex2 != 0u {
        let b = textureSampleBias(tex2, samp, base_uv_of(uv), bias);
        if material.blend4 != 0u {
            let fw = four_way_blend(uv + material.scroll * view.sky.z, blend_layers(in.blend, in.alpha));
            albedo = fw.color;
            cover = fw.cover;
        } else {
            albedo = vec4<f32>(mix(albedo.rgb, b.rgb, terrain_weight(in.alpha)), albedo.a);
        }
    }
    let detail = detail_sample(uv);
    if material.detail_mode != DETAIL_NONE {
        albedo = detail_combine(albedo, detail, cover);
    }
    var grid = vec2<f32>(0.0);
    if (view.opts.x & OPT_GRID_3D) != 0u {
        grid = grid_coverage(in.world, in.normal);
    }
    let len = length(in.normal);
    var n = vec3<f32>(0.0, 0.0, 1.0);
    if len > 1e-5 {
        n = in.normal / len;
    }
    if !front && !wrap {
        n = -n;
    }
    let mode = view.misc.x;
    let shaded = mode == MODE_TEXTURED || mode == MODE_TEXTURED_WIRE || mode == MODE_LIT
        || (view.opts.x & OPT_COMPILED_LIGHT) != 0u;
    var bn = n;
    let mapped = shaded && bump_on();
    let bumped = mapped && bump_diffuse();
    if mapped {
        let base_uv = in.uv * material.inv_tex_size;
        let texel = bump_texel(base_uv, in.alpha, cover);
        var frame = uv_frame(n, in.world, base_uv);
        let tl = length(in.tangent.xyz);
        if abs(in.tangent.w) > 0.5 && tl > 1e-5 {
            let t = in.tangent.xyz / tl;
            let tp = t - n * dot(n, t);
            let tpl = length(tp);
            if tpl > 1e-5 {
                frame.t = tp / tpl;
                frame.b = cross(n, frame.t) * in.tangent.w;
            }
        }
        var v = bump_vector(texel);
        let compiled_lit = (view.opts.x & OPT_COMPILED_LIGHT) != 0u;
        if (mode == MODE_TEXTURED || mode == MODE_TEXTURED_WIRE) && !compiled_lit {
            v = editor_relief(v);
        }
        bn = bump_to_world(v, frame, n);
    }
    let reflection_normal = bn;
    if !bumped {
        bn = n;
    }
    var env = vec3<f32>(0.0);
    let reflects = shaded && BLEND_MODE != 3u;
    if reflects && env_on() {
        let bl = length(reflection_normal);
        let en = select(n, reflection_normal / bl, bl > 1e-5);
        env = env_reflection(in.world, en, in.cube, in.uv * material.inv_tex_size, albedo.a, in.alpha, vec3<f32>(1.0), false);
    }
    let glow = self_illum_mask(albedo.a, in.uv * material.inv_tex_size);
    let glow_tint = material.self_illum.rgb;
    if BLEND_MODE == 3u {
        if (material.flags & M_DECAL_MODULATE) != 0u && albedo.a <= 0.0 {
            discard;
        }
        if view.misc.x == MODE_FLAT {
            return MeshPixel(vec4<f32>(0.5, 0.5, 0.5, 1.0), mask);
        }
        fog_far_clip(in.world);
        let m = modulate_output(albedo, material.tint * in.tint);
        return MeshPixel(vec4<f32>(mix(m.rgb, vec3<f32>(0.5), fog_amount(in.world)), m.a), mask);
    }
    albedo.a = material_texture_alpha(albedo.a);
    albedo = albedo * material_tint() * in.tint;
    let cutout = ALPHA_TEST && in.state.z != 0u;
    let threshold = select(material.alpha_ref, clamp(material.alpha_ref + view.lit_canopy.y, 0.001, 1.0),
        cutout && view.lit_canopy.y != 0.0);
    if view.bs2.z != 0u && BLEND_MODE == 0u && (material.flags & M_ALPHA_COVERAGE) != 0u {
        // Four coverage steps around the authored cutout threshold.
        let coverage = clamp(0.5 + (albedo.a - threshold) / max(fwidth(albedo.a), 0.05), 0.0, 1.0);
        let count = u32(round(coverage * 4.0));
        mask = array<u32, 5>(0u, 1u, 9u, 13u, 15u)[count];
        if mask == 0u { discard; }
    } else if (ALPHA_TEST || (material.flags & M_ALPHA_TEST) != 0u) && albedo.a < threshold {
        discard;
    }
    if in.fade < 1.0 && in.fade < bayer4(in.clip.xy) {
        discard;
    }
    // CSEET Contact X-ray: the receiving object is see-through.
    if (in.state.x & F_XRAY) != 0u && bayer4(in.clip.xy) < 0.6 {
        discard;
    }
    let unlit = (material.flags & M_UNLIT) != 0u;
    var rgb: vec3<f32>;
    var lit_by = vec3<f32>(1.0);
    let surface = select(vec4<f32>(0.0), surface_light(in.state.x, in.clip.xy), mode != MODE_FLAT);
    let surface_lit = surface.a != 0.0;
    if surface_lit {
        let scale = abs(surface.a);
        lit_by = select(surface.rgb, vec3<f32>(1.0), unlit);
        if surface.a < 0.0 {
            rgb = srgb_to_linear(min(linear_to_srgb(albedo.rgb) * lit_by, vec3<f32>(1.0))) * scale;
        } else {
            rgb = albedo.rgb * lit_by * scale;
        }
        rgb = mix(rgb, albedo.rgb * glow_tint * scale, glow);
    } else if in.baked.w > 0.5 && mode != MODE_FLAT {
        var baked = in.baked.rgb;
        let ambient_leaf = cutout && in.static_light.w < 0.5 && !unlit;
        let limit = select(4u, u32(view.lit_canopy.w), ambient_leaf);
        var sun = vec4<f32>(1.0);
        if ambient_leaf && view.lit_canopy.x > 0.0 && view.misc.y > 0u {
            sun = vec4<f32>(lights[0].dir.xyz, mix(1.0, sun_visibility(in.world, n, in.clip.xy, (in.state.x & F_SKY_3D) != 0u), view.lit_canopy.x));
        }
        if bumped || wrap || limit < 4u || sun.w < 1.0 {
            baked = model_light_px(in.light_rec, in.static_light, in.world, bn, wrap, limit, sun);
        }
        baked = max(baked + direct_lighting_from(in.world, n, bn, in.clip.xy, in.state.x, true, true, model_sample_origin(in.light_rec, in.world), wrap) * bitcast<f32>(view.misc.z), vec3<f32>(0.0));
        lit_by = select(baked / max(bitcast<f32>(view.misc.z), 1e-4), vec3<f32>(1.0), unlit);
        rgb = select(albedo.rgb * baked, albedo.rgb * bitcast<f32>(view.misc.z), unlit);
        rgb = mix(rgb, albedo.rgb * glow_tint * bitcast<f32>(view.misc.z), glow);
    } else if mode == MODE_FLAT && (view.opts.x & OPT_NEUTRAL_FLAT) != 0u {
        rgb = select(albedo.rgb * textured_shade(n), albedo.rgb, unlit);
    } else if mode == MODE_FLAT {
        rgb = unpack_srgba(in.state.y).rgb * editor_shade(n);
    } else if mode == MODE_LIT {
        if !unlit {
            lit_by = lighting_world(in.world, n, bn, in.clip.xy, in.state.x, in.state.z != 0u, wrap)
                + projector_light(in.world, bn);
        }
        if (view.opts.x & OPT_LIT_LDR) != 0u {
            rgb = select(ldr_lightmap_shade(albedo.rgb, lit_by), albedo.rgb, unlit);
        } else {
            rgb = select(albedo.rgb * lit_by, albedo.rgb, unlit);
        }
        rgb = mix(rgb, albedo.rgb * glow_tint, glow);
    } else if mode == MODE_UNSHADED {
        rgb = albedo.rgb;
    } else {
        var shade = vec3<f32>(textured_shade(bn));
        if (view.opts.x & OPT_TEXTURED_PROJECTORS) != 0u {
            // No exposure in this mode: strong lights saturate softly.
            let p = projector_light(in.world, bn);
            shade += 2.0 * p / (vec3<f32>(1.0) + p);
        }
        rgb = select(albedo.rgb * shade, albedo.rgb, unlit);
    }
    // Attenuate thin model cutouts before reflections and atmospheric scattering.
    if ALPHA_TEST && in.state.z != 0u && !unlit && all(glow == vec3<f32>(0.0)) {
        // Keep the unadjusted linear result, including local and styled lights.
        // VHV and ambient-cube props are distinct Source lighting paths.
        let source_leaf = rgb;
        // Preserve the leaf texture in deep shade. Use only a lower bound,
        // so sunlit fragments never get a second contribution.
        if view.lit_response.y > 0.0 {
            var ambient = view.ambient.rgb;
            if view.lit_foliage.x > 0.0 && view.indirect_b.w > 0.5 {
                // Thin leaves receive diffuse bounce on both sides. Fade back to
                // the map ambient when either side has incomplete probe coverage.
                let front = indirect_light(in.world, bn);
                let back = indirect_light(in.world, -bn);
                let coverage = min(front.w, back.w);
                let bounce = (front.rgb + back.rgb) * (0.5 * view.lit_response.x);
                ambient = mix(ambient, bounce, view.lit_foliage.x * clamp(coverage, 0.0, 1.0));
            }
            // A uniform fill can erase the difference between sheltered and open leaves.
            if view.lit_canopy.x > 0.0 && in.baked.w > 0.5 && in.static_light.w < 0.5 {
                let base = model_record(in.light_rec);
                if base != NO_MODEL_LIGHT {
                    let local = (model_ambient(base, n) + model_ambient(base, -n)) * 0.5;
                    let energy = dot(local, vec3<f32>(0.2126, 0.7152, 0.0722));
                    let reference = dot(ambient, vec3<f32>(0.2126, 0.7152, 0.0722));
                    let visibility = clamp(sqrt(energy / max(reference, 0.0001)), 0.15, 1.0);
                    ambient *= mix(1.0, visibility, view.lit_canopy.x);
                }
            }
            let fill = albedo.rgb * ambient * view.lit_response.y;
            rgb = max(rgb, fill);
        }
        if view.lit_material.w != 1.0 {
            let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
            rgb = max(mix(vec3<f32>(luma), rgb, view.lit_material.w), vec3<f32>(0.0));
        }
        rgb *= view.lit_material.x;
        if view.lit_canopy.z != 1.0 {
            let energy = max(dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0001);
            rgb *= pow(energy / 0.055, view.lit_canopy.z - 1.0);
        }
        // Compress only the bright end of shaded cutouts. A shared RGB
        // multiplier keeps the hue intact and leaves deep shadows alone.
        if view.lit_response.w > 0.0 {
            let peak = max(rgb.r, max(rgb.g, rgb.b));
            let excess = max(peak - 0.14, 0.0);
            rgb /= 1.0 + view.lit_response.w * excess * 2.0;
        }
        if in.baked.w > 0.5 && (view.opts.x & OPT_COMPILED_FULLBRIGHT) == 0u {
            let preserve = select(view.lit_foliage.w, view.lit_foliage.z, in.static_light.w > 0.5);
            rgb = mix(rgb, source_leaf, preserve);
        }
    }
    if (material.flags & M_SST_TERRAIN) != 0u && !unlit {
        if view.lit_response.z != 1.0 {
            let grey = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
            rgb = max(mix(vec3<f32>(grey), rgb, view.lit_response.z), vec3<f32>(0.0));
        }
        rgb *= view.lit_material.z;
    }
    if reflects {
        let scale = env_light_scale(in.cube, lit_by);
        let env_scale = select(select(1.0, bitcast<f32>(view.misc.z), in.baked.w > 0.5 && !unlit), abs(surface.a), surface_lit);
        rgb += env * scale * env_scale;
    }
    if mode != MODE_FLAT && material.detail_mode != DETAIL_NONE {
        rgb = detail_post_lighting(rgb, detail);
    }
    if mode == MODE_LIT && in.baked.w <= 0.5 && !surface_lit {
        rgb *= bitcast<f32>(view.misc.w);
    }
    let flags = in.state.x;
    let is_model = in.state.z != 0u;
    if (view.opts.x & OPT_WALKABLE) != 0u && n.z > 0.0 && n.z < 0.7 {
        rgb = mix(rgb, vec3<f32>(1.0, 0.25, 0.05), 0.45);
    }
    if !is_model && (view.opts.x & OPT_GRID_3D) != 0u {
        rgb = grid_3d_mix(rgb, grid, in.world);
    }
    rgb *= controlled_shadow(in.world);
    if (flags & F_INSTANCE) != 0u {
        rgb = mix(rgb, INSTANCE_RGB * (0.4 + dot(rgb, vec3<f32>(0.3, 0.59, 0.11))), 0.45);
    }
    if (flags & F_INVALID) != 0u {
        rgb = mix(rgb, INVALID_RGB, 0.5);
    }
    if (flags & F_DIMMED) != 0u {
        let grey = dot(rgb, vec3<f32>(0.3, 0.59, 0.11));
        rgb = mix(vec3<f32>(grey), rgb, 0.4) * 0.3;
    }
    let selected = (flags & F_SELECTED) != 0u;
    if selected {
        rgb = mix(rgb, view.selection.rgb, view.selection.a);
    }
    if (flags & F_HOVERED) != 0u {
        rgb = mix(rgb, vec3<f32>(1.0), 0.18);
    }
    if BLEND_MODE == 2u {
        rgb = apply_fog_black(rgb, in.world);
    } else {
        rgb = apply_fog(rgb, in.world);
    }
    if BLEND_MODE != 2u && view.sky_tint.w > 0.0 {
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        rgb = mix(rgb, view.sky_tint.rgb * (0.15 + luma), view.sky_tint.w);
    }
    if BLEND_MODE == 0u {
        return MeshPixel(vec4<f32>(rgb, 1.0), mask);
    }
    if surface_lit {
        rgb = min(rgb, vec3<f32>(1.0));
    }
    var a: f32;
    if TINT_OPACITY {
        a = in.tint.a;
    } else {
        a = clamp(albedo.a * material.alpha_scale, 0.0, 1.0);
    }
    if selected {
        a = max(a, 0.6);
    }
    if BLEND_MODE == 2u {
        return MeshPixel(vec4<f32>(rgb * a, 0.0), mask);
    }
    return MeshPixel(vec4<f32>(rgb, a), mask);
}

@fragment
fn fs_depth(in: VsOut) -> @location(0) vec4<f32> {
    fog_far_clip(in.world);
    if in.fade < 1.0 && in.fade < bayer4(in.clip.xy) {
        discard;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_fill(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(view.selection.rgb, view.grid3d.w);
}

fn game_wire_skipped(flags: u32) -> bool {
    let entity = (flags & F_BRUSH_ENTITY) != 0u;
    let other_set = (WIRE_SET == 1u && entity) || (WIRE_SET == 2u && !entity);
    return other_set || hidden_in_view(flags) || (flags & (F_GAME_HIDDEN | F_DISPLACEMENT | F_NO_GAME_WIRE | F_ROPE)) != 0u;
}

struct WireOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_chunk_wire(
    @location(0) pos: vec3<f32>,
    @location(3) slot: u32,
) -> WireOut {
    var out: WireOut;
    if game_wire_skipped(object_state(slot).flags) {
        out.clip = COLLAPSED;
    } else {
        out.clip = view.view_proj * vec4<f32>(pos, 1.0);
    }
    return out;
}

@vertex
fn vs_chunk_outline(
    @location(0) pos: vec3<f32>,
    @location(2) nrm_alpha: u32,
    @location(3) slot: u32,
) -> WireOut {
    var out: WireOut;
    let n = unpack_normal(nrm_alpha);
    let facing = dot(n, view.eye.xyz - pos) >= -0.01 * length(n);
    if game_wire_skipped(object_state(slot).flags) || !facing {
        out.clip = COLLAPSED;
    } else {
        out.clip = view.view_proj * vec4<f32>(pos, 1.0);
    }
    return out;
}

fn lod_metric(origin: vec3<f32>) -> f32 {
    let up = view.up.xyz * 0.5;
    let c1 = view.view_proj * vec4<f32>(origin + up, 1.0);
    let c2 = view.view_proj * vec4<f32>(origin - up, 1.0);
    let y1 = select(c1.y * 1000.0, c1.y / c1.w, c1.w >= 0.001);
    let y2 = select(c2.y * 1000.0, c2.y / c2.w, c2.w >= 0.001);
    let width = 2.0 * view.lit_sampling.z * view.viewport.y * abs(y2 - y1) * 0.5;
    return select(0.0, 100.0 / width, width != 0.0);
}

@vertex
fn vs_model_lod(
    @location(0) pos: vec3<f32>,
    @location(3) lod_lo: u32,
    @location(13) lod_hi: u32,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) tint: vec4<f32>,
    @location(10) slot: u32,
    @location(12) fade: vec2<f32>,
    @location(15) cube: u32,
) -> WireOut {
    var out: WireOut;
    let m = mat4x4<f32>(m0, m1, m2, m3);
    let dpos = instance_deform(cube, pos, vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0)).pos;
    let metric = lod_metric(m3.xyz);
    let picked = metric >= bitcast<f32>(lod_lo) && metric < bitcast<f32>(lod_hi);
    let gone = tint.a <= 0.0 || model_fade(m3.xyz, fade) <= 0.0;
    if game_wire_skipped(object_state(slot).flags) || !picked || gone {
        out.clip = COLLAPSED;
    } else {
        out.clip = view.view_proj * (m * vec4<f32>(dpos, 1.0));
    }
    return out;
}

@fragment
fn fs_game_wire() -> @location(0) vec4<f32> {
    let c = vec3<f32>(f32(WIRE_RGB & 255u), f32((WIRE_RGB >> 8u) & 255u), f32((WIRE_RGB >> 16u) & 255u)) / 255.0;
    return vec4<f32>(srgb_to_linear(c), 1.0);
}

@fragment
fn fs_mask(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}

fn beyond_sky(in: VsOut) -> bool {
    if (view.opts.x & OPT_SKY_CUT) == 0u {
        return false;
    }
    let uv = in.clip.xy * view.viewport.zw;
    var k = i32(max(view.sun_soft.y, 0.0) + 0.5);
    if view.sun_soft.z < 0.5 {
        let cut = cut_depth_at(sun_cut_map, uv, u32(k));
        return cut > 0.0 && in.clip.z < cut + view.sun_soft.x;
    }
    loop {
        if k < 0 {
            return false;
        }
        let cut = cut_depth_at(sun_cut_map, uv, u32(k));
        if cut > 0.0 {
            return in.clip.z < 1.0 - cut + view.sun_soft.x;
        }
        k -= 1;
    }
    return false;
}

@fragment
fn fs_shadow_cut(in: VsOut) {
    if beyond_sky(in) {
        discard;
    }
}

@fragment
fn fs_sky_cut(in: VsOut) {
    if dot(in.normal, view.forward.xyz) <= 0.0 {
        discard;
    }
}

@fragment
fn fs_sky_peel(in: VsOut) {
    if dot(in.normal, view.forward.xyz) <= 0.0 {
        discard;
    }
    let below = u32(max(view.sun_soft.y - 0.5, 0.0));
    let prev = cut_depth_at(sun_cut_map, in.clip.xy * view.viewport.zw, below);
    if prev <= 0.0 || in.clip.z >= prev - view.sun_soft.x {
        discard;
    }
}

@fragment
fn fs_shadow_alpha(in: VsOut) {
    let bias = view.lit_sampling.x + select(0.0, view.lit_sampling.y, in.state.z != 0u);
    let t = textureSampleBias(tex, samp, in.uv * material.inv_tex_size, bias).a;
    let a = material_texture_alpha(t) * material.tint.a;
    let threshold = select(material.alpha_ref, clamp(material.alpha_ref + view.lit_canopy.y, 0.001, 1.0),
        in.state.z != 0u && view.lit_canopy.y != 0.0);
    if a < threshold || beyond_sky(in) {
        discard;
    }
}
