// Snow that blows off a crest, after light.wgsl: a flat thread that streams downwind, turned about its own length to the eye.
struct Thread {
    @builtin(position) clip: vec4f,
    // Along it from 0 to 1, and across it from -1 to 1.
    @location(0) at: vec2f,
    // Its length, how much of it shows, its age and its luck.
    @location(1) @interpolate(flat) own: vec4f,
}
// Map units a second.
const SPEED = 4.2;
// Its middle line: level off the crest, then down as the slope falls away under it.
fn line_at(foot: vec4f, own: f32, u: f32) -> vec3f {
    let far = u*foot.w;
    let bow = (own-.5)*5.*u*u;
    return foot.xyz+vec3(.966*far+.259*bow,-.259*far+.966*bow,1.6*u-6.*u*u);
}
@vertex fn drift(@builtin(vertex_index) i: u32, @location(0) foot: vec4f, @location(1) own: vec3f) -> Thread {
    let at = vec2(f32(i>>1u)/8.,f32(i&1u)*2.-1.);
    let middle = line_at(foot,own.z,at.x);
    let way = line_at(foot,own.z,at.x+.01)-middle;
    let side = normalize(cross(way,board.eye-middle));
    let p = middle+side*at.y*(.9+2.3*at.x);
    var clip = board.view*vec4(p,1.);
    // As deep as a place a little nearer, so that the slope under it does not cut it with a line.
    let near = board.view*vec4(p+normalize(board.eye-p)*2.,1.);
    clip.z = near.z/near.w*clip.w;
    return Thread(clip,at,vec4(foot.w,own.x,own.y,own.z));
}
fn chance(p: vec2f) -> f32 { return fract(sin(dot(p,vec2(12.9898,78.233)))*43758.547); }
fn grains(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let t = f*f*(3.-2.*f);
    return mix(mix(chance(i),chance(i+vec2(1.,0.)),t.x),mix(chance(i+vec2(0.,1.)),chance(i+vec2(1.)),t.x),t.y);
}
@fragment fn drift_color(v: Thread) -> @location(0) vec4f {
    let far = v.at.x*v.own.x;
    // What the wind carries keeps its shape on the way, in long streaks.
    let gone = far-SPEED*v.own.z;
    let streak = .65*grains(vec2(gone*.22,v.at.y*1.7+40.*v.own.w))+.35*grains(vec2(gone*.5,v.at.y*3.6+90.*v.own.w));
    // The first of it has come only so far.
    let front = 1.-smoothstep(-5.,0.,far-SPEED*v.own.z);
    let edge = 1.-v.at.y*v.at.y;
    let body = edge*edge*smoothstep(0.,.1,v.at.x)*pow(1.-v.at.x,1.4)*front;
    return vec4(.945,.95,.945,.5*v.own.y*body*smoothstep(.22,.72,streak));
}
