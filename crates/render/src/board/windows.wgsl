// After light.wgsl. The windows that a town of tall buildings opens before the pieces behind it and among its towers
// (`windows.rs`).

// From here up a building may open. An ordinary house and its street stay whole.
const LOW = 4.;
const OPEN = 6.5;

// How far a place on a town has made way, 0 to 1. `foot` is how high the town stands, `own` where its windows begin in
// `board.windows` and how many it has.
fn window(p: vec3f, foot: f32, own: vec2u) -> f32 {
    if own.y == 0u || p.z-foot <= LOW { return 0.; }
    let way = normalize(p-board.eye);
    let over = way.xy/max(length(way.xy),.0001);
    var most = 0.;
    for (var i = own.x; i < own.x+own.y; i++) {
        let ball = board.windows[i];
        // Only what stands before the piece hides it. Measured over the ground: a low wall close before it is no nearer to an
        // eye high above than its head is. A shield or a spear reaches out beside it, so a tower level with it opens too.
        let before = dot(ball.xy-p.xy,over);
        if before <= -2. { continue; }
        let to = ball.xyz-board.eye;
        let off = length(to-way*dot(to,way))/ball.w;
        most = max(most,(1.-smoothstep(1.,1.5,off))*smoothstep(-2.,2.,before));
    }
    return most*smoothstep(LOW,OPEN,p.z-foot);
}
