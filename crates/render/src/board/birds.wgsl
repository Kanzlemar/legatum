// Birds on the wing and their shadows, after light.wgsl: `birds.rs` says where. Each bird is sixteen triangles, `wide` from
// wing tip to wing tip.
struct Bird {
    @location(0) at: vec3f,
    // Its heading, clockwise from the east.
    @location(1) turn: f32,
    @location(2) wide: f32,
    // How far its wings are raised, and how far it leans into its turn.
    @location(3) beat: f32,
    @location(4) bank: f32,
    // 1 for a gull, 0 for a bird of the fields.
    @location(5) gull: f32,
    // Where its shadow falls, and how much of it shows.
    @location(6) under: vec4f,
}
struct Wing { @builtin(position) clip: vec4f, @location(0) p: vec3f, @location(1) n: vec3f, @location(2) color: vec3f }
// Forward and to the side: an arm that reaches forward to the wrist, a hand swept back from it, then half the body and tail.
const HALF = array<vec2f,24>(
    vec2(.10,0.),vec2(-.09,0.),vec2(.15,.20),
    vec2(-.09,0.),vec2(-.04,.22),vec2(.15,.20),
    vec2(.15,.20),vec2(-.04,.22),vec2(.07,.37),
    vec2(-.04,.22),vec2(-.03,.36),vec2(.07,.37),
    vec2(.07,.37),vec2(-.03,.36),vec2(-.09,.50),
    vec2(.26,0.),vec2(-.10,0.),vec2(.08,.055),
    vec2(-.10,0.),vec2(-.13,.035),vec2(.08,.055),
    vec2(-.10,0.),vec2(-.27,0.),vec2(-.26,.075));
@vertex fn bird(@builtin(vertex_index) i: u32, b: Bird) -> Wing {
    let half_ = HALF[i%24u];
    let side = select(-1.,1.,i < 24u);
    let out = half_.y;
    // The arms rise and the hands droop, so that the wing is bent at the wrist.
    let hand = max(out-.21,0.);
    let up = out*(.22+b.beat)-hand*(.34-.6*b.beat);
    let bend = side*(.22+b.beat-select(0.,.34-.6*b.beat,out > .3));
    // Leaning lifts the outer wing.
    let q = vec3(half_.x,side*out,up-side*out*b.bank)*b.wide;
    let c = cos(b.turn);
    let s = sin(b.turn);
    let p = b.at+vec3(c*q.x-s*q.y,s*q.x+c*q.y,q.z);
    let tilt = -bend+b.bank;
    let n = normalize(vec3(-s*tilt,c*tilt,1.));
    let tip = smoothstep(.34,.48,out);
    let body = 1.-smoothstep(.0,.09,out);
    let gull = mix(mix(vec3(.47,.47,.45),vec3(.66,.64,.58),body),vec3(.12,.12,.12),tip);
    let field = mix(mix(vec3(.085,.068,.052),vec3(.13,.105,.08),body),vec3(.035,.030,.027),tip);
    return Wing(board.view*vec4(p,1.),p,n,mix(field,gull,b.gull));
}
@fragment fn bird_color(v: Wing) -> @location(0) vec4f {
    return vec4(lit(v.color,normalize(v.n),v.p,v.clip.xy,.85,.03,1.),1.);
}

struct Shade { @builtin(position) clip: vec4f, @location(0) at: vec2f, @location(1) @interpolate(flat) shown: f32 }
// A soft patch, wider along the wings, flat on the ground.
@vertex fn bird_shade(@builtin(vertex_index) i: u32, b: Bird) -> Shade {
    let at = vec2(f32(i&1u),f32(i>>1u))*2.-1.;
    let c = cos(b.turn);
    let s = sin(b.turn);
    let q = at*vec2(.32,.56)*b.wide;
    let p = b.under.xyz+vec3(c*q.x-s*q.y,s*q.x+c*q.y,0.);
    var clip = board.view*vec4(p,1.);
    // As deep as a place a little nearer than its middle, or a rise in the ground would cut it.
    let near = board.view*vec4(b.under.xyz+normalize(board.eye-b.under.xyz)*4.,1.);
    clip.z = near.z/near.w*clip.w;
    return Shade(clip,at,b.under.w);
}
@fragment fn bird_shade_color(v: Shade) -> @location(0) vec4f {
    return vec4(.07,.08,.10,.42*v.shown*smoothstep(1.,.1,length(v.at)));
}
