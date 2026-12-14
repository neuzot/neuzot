// Coordinates are in Wayland surface pixels. The foreground is premultiplied RGBA.
@group(0) @binding(0) var labels: texture_2d<f32>;
struct Vertex {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) selection: i32,
}
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) state: u32) -> Vertex {
    let xy = array(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3));
    return Vertex(vec4f(xy[v],0,1), i32(state)-1);
}
fn color(argb: u32) -> vec4f {
    let c = unpack4x8unorm(argb).bgra;
    return vec4f(c.rgb*c.a,c.a);
}
fn over(top: vec4f, bottom: vec4f) -> vec4f {
    return top + bottom*(1.0-top.a);
}
@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    let p = v.pos.xy - vec2f(CENTER);
    let r = length(p);
    let deg = (degrees(atan2(p.x,-p.y))+360.0)%360.0;
    let quadrant = floor((deg+45.0)/90.0);
    let offset = deg-quadrant*90.0;
    let card = abs(offset)<HALF;
    let slot = (i32(quadrant)*2 + select(i32(sign(offset)),0,card)+8)%8;
    let selected = slot == v.selection;
    let radius = select(DIAG,CARD,card);
    let base = select(select(color(DIAG_BG),color(CARD_BG),card),color(ACT),selected);
    let fade = 1.0-smoothstep(radius*0.6,radius,r);
    var bg = base*fade;
    let edge = abs(abs(offset)-HALF)*0.017453293*r;
    let divider = (1.0-smoothstep(0.15,1.15,edge))*(1.0-smoothstep(DIAG-1.0,DIAG,r));
    bg = over(color(DIVIDER)*divider,bg);
    let light = max(0.0, dot(p,vec2f(-0.45,-0.89))/INNER);
    let core = over(color(LIGHT)*light*0.09,color(CORE_BG));
    bg = mix(core,bg,smoothstep(INNER-0.5,INNER+0.5,r));
    bg = over(color(RING)*(1.0-smoothstep(0.6,1.6,abs(r-INNER))),bg);
    bg = over(color(RING2)*(1.0-smoothstep(0.0,1.0,abs(r-INNER+3.0))),bg);
    return over(textureLoad(labels, vec2i(v.pos.xy), 0),bg);
}
