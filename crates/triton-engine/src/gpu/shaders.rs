//! GLSL ES 3.0 sources, assembled from shared snippets at [`super::Gpu::new`].
//!
//! Every pass works in physical (buffer) px. Instances may carry a rotation
//! (radians, clockwise in y-down screen space) about their `dst` center; the
//! vertex shaders rotate the quad and fragment shaders evaluate SDFs, masks
//! and gradients in the instance's own unrotated frame, so rotated content
//! stays analytically anti-aliased.

const HEADER: &str = "#version 300 es\nprecision highp float;\n";

/// Shared vertex-stage helpers.
const VS_COMMON: &str = r"
uniform vec2 u_view;

vec2 rotate2(vec2 v, float a) {
    float s = sin(a);
    float c = cos(a);
    return vec2(c * v.x - s * v.y, s * v.x + c * v.y);
}

// Place quad-local `local` (px from the unrotated top-left of a `size` box)
// on screen, rotated by `angle` about `origin + size / 2`.
vec2 place(vec2 origin, vec2 size, vec2 local, float angle) {
    vec2 half_size = size * 0.5;
    return origin + half_size + rotate2(local - half_size, angle);
}

vec4 clip_pos(vec2 px) {
    return vec4(px.x / u_view.x * 2.0 - 1.0, 1.0 - px.y / u_view.y * 2.0, 0.0, 1.0);
}

// Rotated quads grow a 1.5 px AA apron so analytic edges are not cut by the
// rasterized quad boundary. Unrotated quads keep their exact footprint.
float aa_margin(float angle) {
    return abs(angle) > 1e-6 ? 1.5 : 0.0;
}
";

const FS_EDGE_FADE: &str = r"
uniform vec4 u_fade_rect;
uniform vec4 u_fade_widths;
uniform vec4 u_round_rect;
uniform vec4 u_round_radii;

// Coverage of a rounded rect (`tl, tr, br, bl` radii), a pixel of antialiasing.
float round_clip_alpha(vec2 px, vec4 rect, vec4 r) {
    if (r.x <= 0.0 && r.y <= 0.0 && r.z <= 0.0 && r.w <= 0.0) {
        return 1.0;
    }
    vec2 half_size = rect.zw * 0.5;
    vec2 p = px - (rect.xy + half_size);
    float rad = p.x < 0.0 ? (p.y < 0.0 ? r.x : r.w) : (p.y < 0.0 ? r.y : r.z);
    rad = min(rad, min(half_size.x, half_size.y));
    vec2 q = abs(p) - half_size + rad;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rad;
    return clamp(0.5 - d, 0.0, 1.0);
}

float edge_fade_alpha(vec2 px, vec4 rect, vec4 w) {
    float a = round_clip_alpha(px, u_round_rect, u_round_radii);
    if (w.x <= 0.0 && w.y <= 0.0 && w.z <= 0.0 && w.w <= 0.0) {
        return a;
    }
    if (w.x > 0.0) {
        a *= smoothstep(0.0, w.x, px.x - rect.x);
    }
    if (w.y > 0.0) {
        a *= smoothstep(0.0, w.y, (rect.x + rect.z) - px.x);
    }
    if (w.z > 0.0) {
        a *= smoothstep(0.0, w.z, px.y - rect.y);
    }
    if (w.w > 0.0) {
        a *= smoothstep(0.0, w.w, (rect.y + rect.w) - px.y);
    }
    return a;
}
";

const FS_SDF: &str = r"
uniform sampler2D u_corner_lut;

// Standard circular rounded-rect SDF.
float sd_round(vec2 p, vec2 b, vec4 r) {
    float rr = (p.y < 0.0) ? ((p.x < 0.0) ? r.x : r.y)
                           : ((p.x < 0.0) ? r.w : r.z);
    rr = clamp(rr, 0.0, min(b.x, b.y));
    vec2 q = abs(p) - b + rr;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rr;
}

// Exact Figma smooth-corner SDF sampled from the 256x256 corner LUT.
float sd_smooth(vec2 p, vec2 b, vec4 r) {
    float rr = (p.y < 0.0) ? ((p.x < 0.0) ? r.x : r.y)
                           : ((p.x < 0.0) ? r.w : r.z);
    rr = clamp(rr, 0.0, min(b.x, b.y));
    if (rr <= 0.001) {
        vec2 q0 = abs(p) - b;
        return length(max(q0, 0.0)) + min(max(q0.x, q0.y), 0.0);
    }
    float s_eff = clamp(min(b.x, b.y) / rr - 1.0, 0.0, 0.6);
    vec2 c = b - abs(p);
    const float LUT_EXTENT = 1.6;
    if (c.x >= 0.0 && c.y >= 0.0) {
        if (c.x < LUT_EXTENT * rr && c.y < LUT_EXTENT * rr) {
            vec2 uv = c / (LUT_EXTENT * rr);
            float d_lut = (texture(u_corner_lut, uv).r - 0.5) * 2.0 * rr;
            return mix(sd_round(p, b, r), d_lut, s_eff / 0.6);
        }
        return -min(c.x, c.y);
    }
    return sd_round(p, b, r);
}

float sd_box(vec2 p, vec2 b, vec4 r, float smoothing) {
    float d_circ = sd_round(p, b, r);
    if (smoothing <= 0.001) {
        return d_circ;
    }
    float d_sm = sd_smooth(p, b, r);
    return mix(d_circ, d_sm, clamp(smoothing, 0.0, 1.0));
}
";

/// Gradient ramp lookup: `u_ramp` holds one 256-texel premultiplied ramp per
/// row. `geom` is in the same local px space as `p`.
const FS_GRADIENT: &str = r"
uniform sampler2D u_ramp;

const float TAU = 6.28318530718;

vec4 gradient_color(vec2 p, vec4 geom, float kind, float row) {
    float t;
    if (kind < 0.5) {
        // Linear: geom = (x0, y0, x1, y1).
        vec2 a = geom.xy;
        vec2 ab = geom.zw - a;
        t = dot(p - a, ab) / max(dot(ab, ab), 1e-6);
    } else if (kind < 1.5) {
        // Radial (elliptical): geom = (cx, cy, rx, ry).
        t = length((p - geom.xy) / max(geom.zw, vec2(1e-3)));
    } else {
        // Conic: geom = (cx, cy, start_angle, 0); radians clockwise from +x.
        vec2 d = p - geom.xy;
        t = fract((atan(d.y, d.x) - geom.z) / TAU);
    }
    vec2 size = vec2(textureSize(u_ramp, 0));
    vec2 uv = vec2((clamp(t, 0.0, 1.0) * (size.x - 1.0) + 0.5) / size.x, (row + 0.5) / size.y);
    vec4 c = texture(u_ramp, uv);
    // Ramps are premultiplied for correct filtering; shaders blend straight.
    return c.a > 1e-5 ? vec4(c.rgb / c.a, c.a) : vec4(0.0);
}
";

const QUAD_VS_MAIN: &str = r"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 i_dst;      // x, y, w, h (buffer px)
layout(location = 2) in vec4 i_radii;    // tl, tr, br, bl (buffer px)
layout(location = 3) in vec4 i_fill;     // straight RGBA or gradient geometry
layout(location = 4) in vec4 i_border;   // straight RGBA (or highlight/shadow)
layout(location = 5) in vec4 i_misc;     // kind, smoothing, border_w_or_blur, opacity
layout(location = 6) in vec4 i_xf;       // rotation, ramp_row + 1, gradient kind, 0

out vec2 v_local;
out vec2 v_half;
out vec2 v_px;
flat out vec4 v_radii;
flat out vec4 v_fill;
flat out vec4 v_border;
flat out vec4 v_misc;
flat out vec4 v_xf;

void main() {
    float angle = i_xf.x;
    // Shadows (2) and capsules (4) already pad their quads.
    float kind = i_misc.x;
    float m = (kind > 1.5 && kind < 2.5) || kind > 3.5 ? 0.0 : aa_margin(angle);
    vec2 local = a_pos * (i_dst.zw + 2.0 * m) - m;
    vec2 px = place(i_dst.xy, i_dst.zw, local, angle);
    v_local = local;
    v_half = i_dst.zw * 0.5;
    v_px = px;
    v_radii = i_radii;
    v_fill = i_fill;
    v_border = i_border;
    v_misc = i_misc;
    v_xf = i_xf;
    gl_Position = clip_pos(px);
}
";

const QUAD_FS_MAIN: &str = r"
in vec2 v_local;
in vec2 v_half;
in vec2 v_px;
flat in vec4 v_radii;
flat in vec4 v_fill;
flat in vec4 v_border;
flat in vec4 v_misc;
flat in vec4 v_xf;

out vec4 frag;

// Accurate Gaussian falloff: 0.5 * erfc(d / (sigma * sqrt(2))) via Abramowitz & Stegun 7.1.26.
// Decays below 1e-5 well before d = 2 * blur so drop shadows never leave a
// rectangular grey floor box on bright light-mode surfaces.
float shadow_falloff(float d, float sigma) {
    float x = d / (max(sigma, 0.5) * 1.41421356);
    float ax = abs(x);
    float t = 1.0 / (1.0 + 0.3275911 * ax);
    float poly = t * (0.254829592
        + t * (-0.284496736
        + t * (1.421413741
        + t * (-1.453152027
        + t * 1.061405429))));
    float erfc_ax = poly * exp(-ax * ax);
    return (x >= 0.0) ? (0.5 * erfc_ax) : (1.0 - 0.5 * erfc_ax);
}

void main() {
    vec2 p = v_local - v_half;
    float kind = v_misc.x;
    float smoothing = v_misc.y;
    float param = v_misc.z;
    float opacity = v_misc.w;
    float fade = edge_fade_alpha(v_px, u_fade_rect, u_fade_widths);

    // Kind 4: Analytic round-capped line segment (capsule) SDF.
    // `i_dst` is the segment's bounding quad padded by radius + AA margin;
    // `i_radii` = (ax, ay, bx, by) in local quad coordinates (buffer px);
    // `v_misc.z` = stroke half-width (radius, buffer px).
    if (kind > 3.5) {
        vec2 a = v_radii.xy;
        vec2 b = v_radii.zw;
        vec2 pa = v_local - a;
        vec2 ba = b - a;
        float denom = dot(ba, ba);
        float h = (denom > 1e-6) ? clamp(dot(pa, ba) / denom, 0.0, 1.0) : 0.0;
        float d = length(pa - ba * h) - param;
        float aa = max(fwidth(d), 0.7);
        float cover = 1.0 - smoothstep(-aa, aa, d);
        float a_out = v_fill.a * cover * opacity * fade;
        frag = vec4(v_fill.rgb * a_out, a_out);
        return;
    }

    // Kind 3: Analytic 9-lobe Wave SDF (`i_radii` = phase, lobe_amp, lobes, 0).
    if (kind > 2.5) {
        float phase = v_radii.x;
        float amp = v_radii.y;
        float lobes = v_radii.z;
        float base_r = min(v_half.x, v_half.y) / (1.0 + amp);
        float ang = atan(p.y, p.x);
        float r_wave = base_r * (1.0 + amp * cos(lobes * ang + phase));
        float d = length(p) - r_wave;
        float aa = max(fwidth(d), 0.7);
        float cover = 1.0 - smoothstep(-aa, aa, d);
        vec4 col = (v_xf.y > 0.5) ? gradient_color(v_local, v_fill, v_xf.z, v_xf.y - 1.0) : v_fill;
        float border_w = param;
        if (border_w > 0.0) {
            float inner = -d - border_w;
            float bcov = cover * (1.0 - smoothstep(-aa, aa, inner));
            float ba = v_border.a * bcov;
            float out_a = ba + col.a * (1.0 - ba);
            vec3 out_rgb = (v_border.rgb * ba + col.rgb * col.a * (1.0 - ba)) / max(out_a, 1e-5);
            col = vec4(out_rgb, out_a);
        }
        float a = col.a * cover * opacity * fade;
        frag = vec4(col.rgb * a, a);
        return;
    }

    // Kind 2: Soft SDF drop shadow. `i_dst` is already expanded by `2 * blur` around
    // the shifted caster rect, so the shifted caster half-size is `v_half - 2 * blur`.
    // `v_border` carries `(offset_x, offset_y, spread, cutout)` in buffer px so we can
    // cleanly cut out the unshifted caster interior under translucent Glass/Thick fills.
    if (kind > 1.5) {
        float blur = max(param, 1.0);
        float pad = blur * 2.0;
        vec2 caster_half = max(v_half - vec2(pad), vec2(0.5));
        float d = sd_round(p, caster_half, v_radii);
        float a = shadow_falloff(d, blur * 0.45) * v_fill.a * opacity;
        // Radial SDF taper to exact zero before the quad boundary (never a square box).
        a *= 1.0 - smoothstep(pad * 0.80, pad, d);
        // Cut out the unshifted caster interior when requested so translucent Glass
        // panels never get darkened/muddied by their own drop shadow bleeding through.
        if (v_border.w > 0.5) {
            vec2 unshifted_p = p + v_border.xy;
            vec2 unshifted_half = max(caster_half - vec2(v_border.z), vec2(0.5));
            vec4 unshifted_r = max(v_radii - vec4(v_border.z), vec4(0.0));
            float d_caster = sd_box(unshifted_p, unshifted_half, unshifted_r, smoothing);
            float aa_c = max(fwidth(d_caster), 0.7);
            float outside = smoothstep(-aa_c, aa_c, d_caster);
            a *= outside;
        }
        a *= fade;
        frag = vec4(v_fill.rgb * a, a);
        return;
    }

    float d = sd_box(p, v_half, v_radii, smoothing);
    float aa = max(fwidth(d), 0.7);
    float cover = 1.0 - smoothstep(-aa, aa, d);

    // Base fill: a straight color, or a gradient ramp sampled in quad space.
    vec4 col = (v_xf.y > 0.5) ? gradient_color(v_local, v_fill, v_xf.z, v_xf.y - 1.0) : v_fill;

    // Inner border ring vs. Glass/Thick top highlight
    float border_w = param;
    if (kind > 0.5) {
        // Kind 1: Glass/Thick subtle perimeter hairline + 1px inner top specular highlight.
        float hl_w = max(border_w, 1.0);
        float rim_band = cover * (1.0 - smoothstep(-aa, aa, -d - hl_w));
        float rr_top = (p.x < 0.0) ? v_radii.x : v_radii.y;
        float top_mask = 1.0 - smoothstep(max(rr_top * 0.45, 1.0), max(rr_top * 1.15, 3.0), v_local.y);
        // Perimeter hairline (~40% of highlight alpha) smoothly rising to 100% along top edge.
        float rim_alpha = v_border.a * mix(0.40, 1.0, top_mask) * rim_band;
        float out_a = rim_alpha + col.a * (1.0 - rim_alpha);
        vec3 out_rgb = (v_border.rgb * rim_alpha + col.rgb * col.a * (1.0 - rim_alpha)) / max(out_a, 1e-5);
        col = vec4(out_rgb, out_a);
    } else if (border_w > 0.0) {
        float inner = -d - border_w;
        float bcov = cover * (1.0 - smoothstep(-aa, aa, inner));
        float ba = v_border.a * bcov;
        float out_a = ba + col.a * (1.0 - ba);
        vec3 out_rgb = (v_border.rgb * ba + col.rgb * col.a * (1.0 - ba)) / max(out_a, 1e-5);
        col = vec4(out_rgb, out_a);
    }

    float a = col.a * cover * opacity * fade;
    frag = vec4(col.rgb * a, a);
}
";

const GLYPH_VS_MAIN: &str = r"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 i_dst;    // x, y, w, h (buffer px)
layout(location = 2) in vec4 i_uv;     // u0, v0, uw, vh (0..1)
layout(location = 3) in vec4 i_color;  // straight RGBA or gradient geometry
layout(location = 4) in vec4 i_misc;   // kind, opacity, rotation, ramp row

out vec2 v_uv;
out vec2 v_px;
out vec2 v_local;
flat out vec4 v_color;
flat out vec4 v_misc;

void main() {
    vec2 local = a_pos * i_dst.zw;
    vec2 px = place(i_dst.xy, i_dst.zw, local, i_misc.z);
    v_uv = i_uv.xy + a_pos * i_uv.zw;
    v_px = px;
    v_local = local;
    v_color = i_color;
    v_misc = i_misc;
    gl_Position = clip_pos(px);
}
";

const GLYPH_FS_MAIN: &str = r"
uniform sampler2D u_mask;
uniform sampler2D u_bitmap;

in vec2 v_uv;
in vec2 v_px;
in vec2 v_local;
flat in vec4 v_color;
flat in vec4 v_misc;

out vec4 frag;

void main() {
    float fade = edge_fade_alpha(v_px, u_fade_rect, u_fade_widths);
    float kind = v_misc.x;
    if (kind > 0.5 && kind < 1.5) {
        vec4 c = texture(u_bitmap, v_uv);
        float a = c.a * v_misc.y * fade;
        frag = vec4(c.rgb * a, a);
        return;
    }
    float m = texture(u_mask, v_uv).r;
    vec4 col = kind > 1.5 ? gradient_color(v_local, v_color, kind - 2.0, v_misc.w) : v_color;
    float a = col.a * m * v_misc.y * fade;
    frag = vec4(col.rgb * a, a);
}
";

const IMAGE_VS_MAIN: &str = r"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 i_dst;      // x, y, w, h (buffer px)
layout(location = 2) in vec4 i_radii;    // tl, tr, br, bl (buffer px) or wave (phase, amp, lobes, 0)
layout(location = 3) in vec4 i_uv0;      // u0, v0, uw, vh into u_tex0
layout(location = 4) in vec4 i_uv1;      // u0, v0, uw, vh into u_tex1 (crossfade target)
layout(location = 5) in vec4 i_border;   // straight RGBA border color
layout(location = 6) in vec4 i_misc;     // clip (0 rounded, 1 wave), smoothing, border_w, opacity
layout(location = 7) in vec4 i_fx;       // crossfade_t, blur, desaturate, premultiplied
layout(location = 8) in vec4 i_xf;       // rotation, 0, 0, 0

out vec2 v_uv0;
out vec2 v_uv1;
out vec2 v_local;
out vec2 v_half;
out vec2 v_px;
flat out vec4 v_uvrect0;
flat out vec4 v_uvrect1;
flat out vec4 v_radii;
flat out vec4 v_border;
flat out vec4 v_misc;
flat out vec4 v_fx;

void main() {
    float angle = i_xf.x;
    float m = aa_margin(angle);
    vec2 local = a_pos * (i_dst.zw + 2.0 * m) - m;
    vec2 t = local / max(i_dst.zw, vec2(1e-3));
    vec2 px = place(i_dst.xy, i_dst.zw, local, angle);
    v_uv0 = i_uv0.xy + t * i_uv0.zw;
    v_uv1 = i_uv1.xy + t * i_uv1.zw;
    v_local = local;
    v_half = i_dst.zw * 0.5;
    v_px = px;
    v_uvrect0 = i_uv0;
    v_uvrect1 = i_uv1;
    v_radii = i_radii;
    v_border = i_border;
    v_misc = i_misc;
    v_fx = i_fx;
    gl_Position = clip_pos(px);
}
";

const IMAGE_FS_MAIN: &str = r"
uniform sampler2D u_tex0;
uniform sampler2D u_tex1;
uniform float u_has_tex1;

in vec2 v_uv0;
in vec2 v_uv1;
in vec2 v_local;
in vec2 v_half;
in vec2 v_px;
flat in vec4 v_uvrect0;
flat in vec4 v_uvrect1;
flat in vec4 v_radii;
flat in vec4 v_border;
flat in vec4 v_misc;
flat in vec4 v_fx;

out vec4 frag;

const float MAX_BLUR_TEXELS = 40.0;
const vec3 REC709 = vec3(0.2126, 0.7152, 0.0722);

// 13-tap disc kernel: all taps are clamped inside the cropped UV rect so blur
// never bleeds neighbouring texels or the cropped-away region of the source.
// `uvrect.zw` may be negative (e.g. Y-flipped FBO layer UVs), so the clamp
// bounds are computed component-wise instead of assuming positive extents.
vec4 blur_sample(sampler2D tex, vec2 uv, vec4 uvrect, float blur) {
    vec2 a = uvrect.xy;
    vec2 b = uvrect.xy + uvrect.zw;
    vec2 lo = min(a, b);
    vec2 hi = max(a, b);
    if (blur <= 0.001) {
        return texture(tex, clamp(uv, lo, hi));
    }
    vec2 r = blur * MAX_BLUR_TEXELS / vec2(textureSize(tex, 0));
    vec4 acc = texture(tex, clamp(uv, lo, hi)) * 4.0;
    vec2 r1 = r * 0.55;
    acc += texture(tex, clamp(uv + vec2( r1.x,  0.0), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2(-r1.x,  0.0), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2(  0.0,  r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2(  0.0, -r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2( r1.x,  r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2(-r1.x,  r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2( r1.x, -r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2(-r1.x, -r1.y), lo, hi)) * 1.5;
    acc += texture(tex, clamp(uv + vec2( r.x,  0.0), lo, hi));
    acc += texture(tex, clamp(uv + vec2(-r.x,  0.0), lo, hi));
    acc += texture(tex, clamp(uv + vec2( 0.0,  r.y), lo, hi));
    acc += texture(tex, clamp(uv + vec2( 0.0, -r.y), lo, hi));
    return acc / 20.0;
}

void main() {
    vec2 p = v_local - v_half;
    float clip_wave = v_misc.x;
    float smoothing = v_misc.y;
    float border_w = v_misc.z;
    float opacity = v_misc.w;
    float crossfade_t = clamp(v_fx.x, 0.0, 1.0);
    float blur = clamp(v_fx.y, 0.0, 1.0);
    float desaturate = clamp(v_fx.z, 0.0, 1.0);
    float premul = v_fx.w;
    float fade = edge_fade_alpha(v_px, u_fade_rect, u_fade_widths);

    vec4 col = blur_sample(u_tex0, v_uv0, v_uvrect0, blur);
    if (u_has_tex1 > 0.5 && crossfade_t > 0.0) {
        vec4 col1 = blur_sample(u_tex1, v_uv1, v_uvrect1, blur);
        col = mix(col, col1, crossfade_t);
    }
    if (desaturate > 0.0) {
        col.rgb = mix(col.rgb, vec3(dot(col.rgb, REC709)), desaturate);
    }

    // Clip: analytic 9-lobe wave SDF (`i_radii` = phase, amp, lobes, 0) or the
    // rounded-corner LUT box SDF shared with QUAD_FS.
    float d;
    if (clip_wave > 0.5) {
        float phase = v_radii.x;
        float amp = v_radii.y;
        float lobes = v_radii.z;
        float base_r = min(v_half.x, v_half.y) / (1.0 + amp);
        float ang = atan(p.y, p.x);
        float r_wave = base_r * (1.0 + amp * cos(lobes * ang + phase));
        d = length(p) - r_wave;
    } else {
        d = sd_box(p, v_half, v_radii, smoothing);
    }
    float aa = max(fwidth(d), 0.7);
    float cover = 1.0 - smoothstep(-aa, aa, d);

    // Inner border ring drawn over the image edge (same math as QUAD_FS).
    if (border_w > 0.0) {
        float inner = -d - border_w;
        float bcov = cover * (1.0 - smoothstep(-aa, aa, inner));
        float ba = v_border.a * bcov;
        float out_a = ba + col.a * (1.0 - ba);
        vec3 out_rgb = (v_border.rgb * ba + col.rgb * col.a * (1.0 - ba)) / max(out_a, 1e-5);
        col = vec4(out_rgb, out_a);
    }

    // FBO layer textures already hold premultiplied RGBA from the ONE,
    // ONE_MINUS_SRC_ALPHA blend into the offscreen pass, while CPU-uploaded
    // images carry straight alpha that still needs premultiplying here.
    if (premul > 0.5) {
        float scale_a = cover * opacity * fade;
        frag = col * scale_a;
    } else {
        float a = col.a * cover * opacity * fade;
        frag = vec4(col.rgb * a, a);
    }
}
";

fn assemble(parts: &[&str]) -> String {
    let mut s = String::with_capacity(parts.iter().map(|p| p.len()).sum::<usize>() + HEADER.len());
    s.push_str(HEADER);
    for p in parts {
        s.push_str(p);
    }
    s
}

/// `(vertex, fragment)` sources for the SDF quad pass.
pub(super) fn quad() -> (String, String) {
    (
        assemble(&[VS_COMMON, QUAD_VS_MAIN]),
        assemble(&[FS_EDGE_FADE, FS_SDF, FS_GRADIENT, QUAD_FS_MAIN]),
    )
}

/// `(vertex, fragment)` sources for the glyph / vector-mask pass.
pub(super) fn glyph() -> (String, String) {
    (
        assemble(&[VS_COMMON, GLYPH_VS_MAIN]),
        assemble(&[FS_EDGE_FADE, FS_GRADIENT, GLYPH_FS_MAIN]),
    )
}

/// `(vertex, fragment)` sources for the textured image pass.
pub(super) fn image() -> (String, String) {
    (
        assemble(&[VS_COMMON, IMAGE_VS_MAIN]),
        assemble(&[FS_EDGE_FADE, FS_SDF, IMAGE_FS_MAIN]),
    )
}
