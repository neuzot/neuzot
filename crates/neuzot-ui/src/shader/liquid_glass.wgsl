// Liquid Glass SDF Instanced Shader
// 참고: 사용자가 제공한 Shadertoy Liquid Glass 디자인(둥근 박스, 스펙큘러 보더, 상하단 광택, 소프트 섀도우)을
// 120Hz Wayland UI용 고성능 SDF 패스로 재구성한 WGSL 셰이더입니다.

struct Globals {
    viewport_size: vec2<f32>,
    specular_strength: f32,
    is_light: f32,
    pointer_pos: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> globals: Globals;

struct CapsuleInput {
    // [x, y, width, height] in physical pixels
    @location(0) rect: vec4<f32>,
    // [corner_radius, border_width, active_factor, hover_factor]
    @location(1) params: vec4<f32>,
    @location(2) bg_color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) accent_color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) params: vec4<f32>,
    @location(3) bg_color: vec4<f32>,
    @location(4) border_color: vec4<f32>,
    @location(5) accent_color: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    inst: CapsuleInput,
) -> VertexOutput {
    let is_drop_shadow = inst.params.z <= -1.5 && inst.params.z > -2.5;
    let is_floating = !is_drop_shadow && inst.params.z > -2.5 && inst.params.y >= 1.4;
    let shadow_pad = select(
        select(0.0, 20.0, is_floating),
        max(inst.params.y * 2.2, 4.0),
        is_drop_shadow,
    );
    let x0 = inst.rect.x - shadow_pad;
    let y0 = inst.rect.y - shadow_pad;
    let w = inst.rect.z + shadow_pad * 2.0;
    let h = inst.rect.w + shadow_pad * 2.0;

    // 2 triangles (6 vertices)
    var unit = vec2<f32>(0.0, 0.0);
    switch vid {
        case 0u: { unit = vec2<f32>(0.0, 0.0); }
        case 1u: { unit = vec2<f32>(1.0, 0.0); }
        case 2u: { unit = vec2<f32>(0.0, 1.0); }
        case 3u: { unit = vec2<f32>(0.0, 1.0); }
        case 4u: { unit = vec2<f32>(1.0, 0.0); }
        default: { unit = vec2<f32>(1.0, 1.0); }
    }

    let px = vec2<f32>(x0 + unit.x * w, y0 + unit.y * h);
    let ndc_x = (px.x / globals.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (px.y / globals.viewport_size.y) * 2.0;

    let center = inst.rect.xy + inst.rect.zw * 0.5;

    var out: VertexOutput;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.local_pos = px - center;
    out.half_size = inst.rect.zw * 0.5;
    out.params = inst.params;
    out.bg_color = inst.bg_color;
    out.border_color = inst.border_color;
    out.accent_color = inst.accent_color;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

fn glass_grain(p: vec2<f32>) -> f32 {
    let h = fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    return (h - 0.5) * 0.016;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 0. 전용 Analytic SDF Soft Drop Shadow 패스 (params.z == -2.0)
    // params = [corner_radius, blur_px, -2.0, spread_px]
    if (in.params.z <= -1.5 && in.params.z > -2.5) {
        let blur = max(in.params.y, 1.0);
        let spread = in.params.w;
        let eff_half = max(in.half_size + vec2<f32>(spread, spread), vec2<f32>(1.0, 1.0));
        let r = min(in.params.x, min(eff_half.x, eff_half.y));
        let d = sd_rounded_box(in.local_pos, eff_half, r);
        let sigma = max(blur * 0.52, 1.0);
        let falloff = 0.5 * (1.0 - tanh(d / sigma));
        let a = clamp(in.bg_color.a * falloff + glass_grain(in.clip_pos.xy) * 0.03, 0.0, 1.0);
        if (a <= 0.001) {
            discard;
        }
        return vec4<f32>(in.bg_color.rgb * a, a);
    }

    // 0b. 스튜디오 매트 텍스처 패스 (params.z <= -2.5):
    // 상단 스포트라이트 그라데이션 + 미세 28px 모눈 그리드 + 촉각적 아날로그 필름 그레인
    if (in.params.z <= -2.5) {
        let radius = min(in.params.x, min(in.half_size.x, in.half_size.y));
        let border_w = in.params.y;
        let dist = sd_rounded_box(in.local_pos, in.half_size, radius);
        let aa = max(fwidth(dist), 0.75);
        let body_mask = 1.0 - smoothstep(-aa, aa, dist);
        if (body_mask <= 0.001) {
            discard;
        }

        // 정규화 좌표 (-1..1), 상단 중앙(0, -0.85)에서 부드럽게 퍼지는 스포트라이트
        let nx = in.local_pos.x / max(in.half_size.x, 1.0);
        let ny = in.local_pos.y / max(in.half_size.y, 1.0);
        let spot_dist = length(vec2<f32>(nx * 0.76, (ny + 0.85) * 0.62));
        let spotlight = exp(-spot_dist * spot_dist * 1.35);
        let vignette = clamp(1.0 - dot(vec2<f32>(nx * 0.58, ny * 0.48), vec2<f32>(nx * 0.58, ny * 0.48)), 0.50, 1.0);

        // 미세 32px 아키텍처 모눈 그리드 (Linear 공간 기준 초미세 밝기)
        let grid_step = max(in.params.w, 28.0);
        let gp = abs(fract((in.local_pos + in.half_size) / grid_step) - 0.5) * grid_step;
        let gx = 1.0 - smoothstep(0.0, 1.0, abs(gp.x - grid_step * 0.5));
        let gy = 1.0 - smoothstep(0.0, 1.0, abs(gp.y - grid_step * 0.5));
        let grid_line = max(gx, gy) * (0.0022 + spotlight * 0.0025);

        // 실크 매트 마이크로 그레인 (params.z = -3.0 - noise_strength 로 ui.json 핫리로드 제어)
        let noise_amt = clamp(-in.params.z - 3.0, 0.0, 3.0);
        let grain = glass_grain(in.clip_pos.xy) * noise_amt;

        // 베이스 컬러 + 부드러운 스포트라이트 + 비네트 + 미세 그리드 + 실크 그레인
        var rgb = in.bg_color.rgb * (0.76 * vignette + 0.42 * spotlight);
        rgb = clamp(rgb + vec3<f32>(grid_line + grain), vec3<f32>(0.0), vec3<f32>(1.0));

        // 미세 1px 테두리
        let inner_dist = dist + border_w;
        let border_mask = select(
            0.0,
            body_mask * smoothstep(-aa, aa, inner_dist),
            border_w > 0.05,
        );
        let final_rgb = mix(rgb, in.border_color.rgb, border_mask * in.border_color.a);
        let a = in.bg_color.a * body_mask;
        return vec4<f32>(final_rgb * a, a);
    }

    let radius = min(in.params.x, min(in.half_size.x, in.half_size.y));
    let border_w = in.params.y;
    let is_floating = border_w >= 1.4;
    let is_recessed = in.params.z < -0.5;
    let is_active = max(in.params.z, 0.0);
    let hover = max(in.params.w, 0.0);

    let dist = sd_rounded_box(in.local_pos, in.half_size, radius);
    let aa = max(fwidth(dist), 0.75);

    // 1. 플로팅 레이어(모달/드롭다운) 소프트 앰비언트 섀도우
    var shadow_alpha = 0.0;
    if (is_floating && dist > -aa) {
        let shadow_dist = sd_rounded_box(in.local_pos - vec2<f32>(0.0, 5.0), in.half_size, radius);
        let s_strength = select(0.46, 0.22, globals.is_light > 0.5);
        shadow_alpha = exp(-max(shadow_dist, 0.0) * 0.16) * s_strength;
    }
    let shadow_col = vec4<f32>(0.0, 0.0, 0.0, shadow_alpha);

    // 2. 유리 본체 마스크 (rb1)
    let body_mask = 1.0 - smoothstep(-aa, aa, dist);
    if (body_mask <= 0.001 && shadow_alpha <= 0.002) {
        discard;
    }

    // 정규화된 X, Y 위치 (-1.0..+1.0)
    let nx = clamp(in.local_pos.x / max(in.half_size.x, 1.0), -1.0, 1.0);
    let ny = clamp(in.local_pos.y / max(in.half_size.y, 1.0), -1.0, 1.0);

    // 3. Liquid Glass v2: 리니어 색공간 미세 상단 광택 + 마이크로 그레인(밴딩 제거)
    let top_rim = pow(clamp(1.0 - (ny + 1.0) * 0.85, 0.0, 1.0), 3.0);
    let top_catchlight = pow(clamp(1.0 - (ny + 1.0) * 1.45, 0.0, 1.0), 2.4) * (1.0 - abs(nx) * 0.35);
    let depth_lift = (1.0 - (ny + 1.0) * 0.5) * 0.0045;
    var glass_sheen = top_rim * globals.specular_strength * 0.022 + depth_lift + glass_grain(in.clip_pos.xy) * 0.08;
    if (is_recessed) {
        glass_sheen = glass_grain(in.clip_pos.xy) * 0.10;
    }

    var base_rgb = in.bg_color.rgb;
    let state_tint = clamp(is_active * 0.030 + hover * 0.040, 0.0, 0.08);
    let zed_hover_rgb = vec3<f32>(0.076, 0.076, 0.076); // #4E4E4E in linear sRGB
    let tint_target = select(zed_hover_rgb, in.accent_color.rgb, globals.is_light > 0.5);
    base_rgb = mix(base_rgb, tint_target, state_tint);
    base_rgb = clamp(base_rgb + vec3<f32>(glass_sheen), vec3<f32>(0.0), vec3<f32>(1.0));

    // 4. 절제된 헤어라인 보더 + 상단 스펙큘러 캐치라이트 (border_w == 0 이면 완전한 Borderless)
    let eff_border_w = select(border_w, 1.0, is_recessed);
    let inner_dist = dist + eff_border_w;
    var border_mask = select(
        0.0,
        (1.0 - smoothstep(-aa, aa, dist)) * smoothstep(-aa, aa, inner_dist),
        eff_border_w > 0.05,
    );
    if (is_recessed) {
        let left_edge_dist = in.local_pos.x + in.half_size.x;
        border_mask = 1.0 - smoothstep(0.0, 1.0, left_edge_dist);
    }

    let rim_highlight = mix(0.76, 1.95, top_catchlight);
    let normal_border = vec4<f32>(in.border_color.rgb, clamp(in.border_color.a * rim_highlight, 0.0, 0.65));
    let active_border = vec4<f32>(in.accent_color.rgb, 0.52);
    let border_col = mix(
        normal_border,
        active_border,
        clamp(is_active * 0.95 + hover * 0.3, 0.0, 1.0),
    );

    // 본체와 보더 합성
    let body_alpha = clamp(in.bg_color.a + is_active * 0.10 + hover * 0.05, 0.0, 0.96);
    var final_rgb = mix(base_rgb, border_col.rgb, border_mask * border_col.a);
    let final_alpha = max(body_alpha, border_mask * border_col.a) * body_mask;

    // Pre-multiplied alpha 출력 (Wayland CompositeAlphaMode::PreMultiplied 대응)
    let out_alpha = max(final_alpha, shadow_alpha * (1.0 - body_mask));
    let out_rgb = mix(shadow_col.rgb * shadow_col.a, final_rgb * final_alpha, body_mask);
    return vec4<f32>(out_rgb, out_alpha);
}
