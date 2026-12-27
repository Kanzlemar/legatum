// Birds on the wing, after light.wgsl: `birds.rs` says where. Each is ten triangles, and `wide` from wing tip to wing tip.
struct Bird {
    @location(0) at: vec3f,
    // Its heading, clockwise from the east.
    @location(1) turn: f32,
    @location(2) wide: f32,
    // How far its wings are raised, and how far it leans into its turn.
    @location(3) beat: f32,
    @location(4) bank: f32,
}
struct Wing { @builtin(position) clip: vec4f, @location(0) p: vec3f, @location(1) n: vec3f, @location(2) @interpolate(flat) color: vec3f }
// Forward and to the side. A wing, then half the body with its tail; the other half is their mirror.
const HALF = array<vec2f,15>(
    vec2(.10,.03),vec2(-.07,.03),vec2(.13,.25),
    vec2(-.07,.03),vec2(-.01,.26),vec2(.13,.25),
    vec2(.13,.25),vec2(-.01,.26),vec2(-.05,.50),
    vec2(.23,0.),vec2(-.12,0.),vec2(.04,.05),
    vec2(-.10,0.),vec2(-.27,0.),vec2(-.26,.08));
@vertex fn bird(@builtin(vertex_index) i: u32, b: Bird) -> Wing {
    let half_ = HALF[i%15u];
    let side = select(-1.,1.,i < 15u);
    // The tips rise and fall more than the arms.
    let out = half_.y;
    let up = out*(.10+b.beat)+max(out-.25,0.)*b.beat*.8;
    let bend = side*(.10+b.beat);
    // Leaning lifts the outer wing.
    let q = vec3(half_.x,side*out,up-side*out*b.bank)*b.wide;
    let c = cos(b.turn);
    let s = sin(b.turn);
    let p = b.at+vec3(c*q.x-s*q.y,s*q.x+c*q.y,q.z);
    let tilt = -bend+b.bank;
    let n = normalize(vec3(-s*tilt,c*tilt,1.));
    // White with dark tips, which show over a dark wood and pale water alike.
    let color = mix(vec3(.74,.73,.69),vec3(.05,.047,.045),f32(out > .4));
    return Wing(board.view*vec4(p,1.),p,n,color);
}
@fragment fn bird_color(v: Wing) -> @location(0) vec4f {
    return vec4(lit(v.color,normalize(v.n),v.p,v.clip.xy,.85,.03,1.),1.);
}
