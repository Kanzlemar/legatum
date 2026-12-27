// The wind, before models.wgsl. It blows the way the sea's swell runs (`wind` in ground.wgsl). Long gusts pass over the
// land, and each plant sways a little in its own time.
const WIND = vec2f(.966,-.259);
// How far the wind pushes what stands here, 1 for the strongest gust.
fn push(foot: vec2f) -> vec2f {
    let t = board.seconds;
    let along = dot(foot,WIND);
    let across = dot(foot,vec2(-WIND.y,WIND.x));
    let own = fract(sin(dot(floor(foot*4.),vec2(12.9898,78.233)))*43758.547);
    let gust = .5+.5*sin(.021*along-.55*t+1.3*sin(.017*across+.11*t));
    let sway = sin(1.5*t-.07*along+2.6*own);
    let side = sin(1.15*t+6.28*own);
    return WIND*(.12+(.2+.68*gust)*(.56+.44*sway))+vec2(-WIND.y,WIND.x)*.2*(.3+.7*gust)*side;
}
// A corner of a plant, bent downwind the more the higher it stands. `give` is `wind::give`; nothing else has one.
fn blown(p: vec3f, foot: vec3f, give: vec4u) -> vec3f {
    if give.x == 0u { return p; }
    let up = clamp((p.z-foot.z)*8./f32(give.y),0.,1.);
    // The leaves tremble within the crown.
    let leaf = .16*up*sin(2.1*board.seconds+.8*p.x+.6*p.y+.5*p.z);
    return vec3(p.xy+(push(foot.xy)*up*up+leaf*WIND)*f32(give.x)*.01,p.z);
}
