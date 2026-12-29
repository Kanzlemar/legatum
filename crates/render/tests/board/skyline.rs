//! Towers never hide a piece, and no piece stands among a city's houses (`board/windows.rs`, `Board::make_way`).
use super::*;

const TOWN: i32 = 5 * SIZE[0] + 5;
const PACK: &str = "town-contemporary-city";

/// The pack of a contemporary city with its high buildings `times` as high, or as they are for 1. The skylines have packs of
/// their own to come.
fn raised(times: f32) -> BTreeMap<String, Vec<u8>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/tabletop")
        .join(PACK);
    let read = |name: &str| std::fs::read(folder.join(name)).unwrap();
    let mut list: serde_json::Value = serde_json::from_slice(&read("manifest.json")).unwrap();
    let mut corners = read("mesh.v");
    for (_, model) in list["models"].as_object_mut().unwrap() {
        let high = model["high"].as_f64().unwrap();
        if high < 5. {
            continue;
        }
        model["high"] = (high * f64::from(times)).into();
        for level in model["levels"].as_array().unwrap() {
            let [first, count] = [0, 1].map(|k| level["corners"][k].as_u64().unwrap() as usize);
            for corner in corners[first * 24..(first + count) * 24].chunks_mut(24) {
                let z = f32::from_le_bytes(corner[8..12].try_into().unwrap()) * times;
                corner[8..12].copy_from_slice(&z.to_le_bytes());
            }
        }
    }
    BTreeMap::from([
        ("mesh.v".into(), corners),
        ("mesh.i".into(), read("mesh.i")),
        ("manifest.json".into(), list.to_string().into_bytes()),
    ])
}

/// A large city on open land, its high buildings so many times as high, and these pieces: a kind and a hex each.
fn city(gpu: &Gpu, times: f32, units: &[(&str, i32)]) -> Board {
    let known = vec![true; (SIZE[0] * SIZE[1]) as usize];
    let (size, _) = shores(&[known[1..].to_vec(), vec![false]].concat(), 4., [0; 4]);
    let inland = [255, 0, 90, 58].repeat((size[0] * size[1]) as usize);
    let tiles = vec![("Desert", true, 0); known.len()];
    let packet = serde_json::json!({"format": FORMAT, "seat": 0, "size": SIZE, "tiles": tiles, "wonders": []});
    let mut board = bare_board(gpu, &packet.to_string(), (size, inland));
    let cities = serde_json::json!([0, [[TOWN, 7, 3, 9, "Rome", 0, 0, 0, [200, 40, 40]]]]);
    board.update_cities(&cities.to_string()).unwrap();
    let rows: Vec<_> = (units.iter().enumerate())
        .map(|(id, (kind, _))| serde_json::json!({"id": id, "kind": kind, "color": [20, 80, 200, 255]}))
        .collect();
    board
        .update_units(&serde_json::json!([0, rows]).to_string())
        .unwrap();
    let names = board.packs_wanted().into_iter();
    gpu.install(
        &mut board,
        &names.filter(|n| n.starts_with("unit-")).collect::<Vec<_>>(),
    );
    let folder = app().join("../../assets/tabletop").join(PACK);
    board
        .install_pack(
            &gpu.device,
            &gpu.queue,
            PACK,
            &raised(times),
            &|file, _, to| {
                let sheet = sheet(folder.join(file));
                let open = || image::open(folder.join(file)).unwrap().to_rgba8();
                gpu.send(to, sheet.get_or_init(open));
                Ok(())
            },
        )
        .unwrap();
    pose(&mut board, units);
    board
}

fn pose(board: &mut Board, units: &[(&str, i32)]) {
    let row = |(unit, &(_, home)): (usize, &(&str, i32))| {
        let [x, y] = middle(home);
        [
            unit as f32,
            home as f32,
            x,
            y,
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            x,
            y,
            x,
            y,
        ]
    };
    let rows: Vec<f32> = units.iter().enumerate().flat_map(row).collect();
    assert_eq!(board.pose_units(&rows).len(), units.len());
}

fn look(gpu: &Gpu, board: &mut Board, lean: f32, turn: f32) -> image::RgbaImage {
    let [x, y] = middle(TOWN);
    board
        .set_view([x, y - 30.], 1.6, lean, turn, [360., 260.])
        .unwrap();
    gpu.picture(board, [720, 520])
}

/// Every place where two pictures plainly differ.
fn differ(a: &image::RgbaImage, b: &image::RgbaImage) -> Vec<bool> {
    let far =
        |(a, b): (&image::Rgba<u8>, &image::Rgba<u8>)| (0..3).any(|k| a[k].abs_diff(b[k]) > 24);
    a.pixels().zip(b.pixels()).map(far).collect()
}

/// Whether two pixels have the same colour, however bright each is.
fn same_color(a: &image::RgbaImage, i: usize, b: &image::RgbaImage, k: usize) -> bool {
    let [a, b] = [(a, i), (b, k)].map(|(p, k)| [0, 1, 2].map(|n| f32::from(p.as_raw()[4 * k + n])));
    let with = |c: [f32; 3]| (0..3).map(|n| c[n] * b[n]).sum::<f32>();
    let light = with(a) / with(b).max(1.);
    (0..3).all(|n| (a[n] - light * b[n]).abs() <= 14.)
}

/// The hexes up the screen from the city, and the city's own. A piece there shows as it does without a city, however high the
/// city's towers are, and the towers stay whole round it.
#[test]
fn towers_never_hide_a_piece() {
    let Some(gpu) = gpu() else {
        return eprintln!("skipped: no graphics here");
    };
    let mut hidden = vec![];
    for (kind, home, lean, turn) in [
        ("Tank", TOWN, 35., 0.),
        ("Spearman", TOWN, 35., 0.),
        ("Tank", TOWN - SIZE[0], 50., 0.),
        ("Spearman", TOWN - SIZE[0], 35., 0.),
        ("Spearman", TOWN + SIZE[0], 50., 180.),
        ("Spearman", TOWN - 2 * SIZE[0], 30., 0.),
    ] {
        let named = format!("{kind} {home} {lean} {turn}");
        let unit = [(kind, home)];
        let mut board = city(&gpu, 5.5, &unit);
        let shown = look(&gpu, &mut board, lean, turn);
        assert!(
            shown == look(&gpu, &mut board, lean, turn),
            "{named}: it crawls"
        );
        // Every pixel of the piece itself: the empty land with it and without it. Where the land only grows darker lies its
        // shadow, which falls on a city's houses instead. Ordinary houses may stand before the front of a garrison's base.
        let rows = if home == TOWN { 305 } else { 519 };
        let mut open = city(&gpu, 5.5, &unit);
        open.update_cities("[0,[]]").unwrap();
        let alone = look(&gpu, &mut open, lean, turn);
        open.pose_units(&[]);
        let land = look(&gpu, &mut open, lean, turn);
        let own: Vec<_> = (differ(&alone, &land).into_iter().enumerate())
            .filter(|&(k, differs)| differs && k < 720 * rows && !same_color(&alone, k, &land, k))
            .map(|own| own.0)
            .collect();
        let whole = own.len();
        // The towers change its light, never its place: a pixel of it that another colour covers is hidden.
        // On the city's ground it may stand a pixel lower.
        let seen = [0, 720].map(|down| {
            let same = |k: &&usize| same_color(&shown, **k + down, &alone, **k);
            own.iter().filter(same).count()
        });
        let seen = seen[0].max(seen[1]);
        if let Ok(folder) = std::env::var("LEGATUM_SKYLINE") {
            shown
                .save(Path::new(&folder).join(format!("{}.png", named.replace(' ', "-"))))
                .unwrap();
        }
        println!("{named}: {seen} of {whole}");
        assert!(whole > 1000, "{named}: {whole}");
        if seen * 100 < whole * 95 {
            hidden.push(format!("{named}: {seen} of {whole}"));
        }
    }
    assert!(hidden.is_empty(), "{hidden:?}");
}

/// A city with no piece behind it is drawn whole, and so is one whose buildings are too low to hide any.
#[test]
fn a_city_that_hides_nothing_stays_whole() {
    let Some(gpu) = gpu() else {
        return eprintln!("skipped: no graphics here");
    };
    let before = [("Spearman", TOWN + 2 * SIZE[0])];
    let count = |times: f32, unit: &[(&str, i32)]| {
        let mut board = city(&gpu, times, unit);
        let with = look(&gpu, &mut board, 50., 0.);
        board.pose_units(&[]);
        let without = look(&gpu, &mut board, 50., 0.);
        // Above the middle of the picture, where the towers stand and the one before the city doesn't reach.
        let differs = differ(&with, &without);
        differs[..720 * 230].iter().filter(|p| **p).count()
    };
    assert_eq!(count(5.5, &before), 0);
    assert!(count(5.5, &[("Spearman", TOWN - SIZE[0])]) > 1000);
}

/// Draws a folder of pictures, `LEGATUM_SKYLINE`: a city and an army round it, from some sides.
#[test]
#[ignore = "draws pictures to look at"]
fn skyline_pictures() {
    let folder = PathBuf::from(std::env::var("LEGATUM_SKYLINE").unwrap());
    let gpu = gpu().unwrap();
    let w = SIZE[0];
    // Its odd row lies half a hex to the right.
    let army = [
        ("Spearman", TOWN),
        ("Tank", TOWN - w),
        ("Horseman", TOWN - w + 1),
        ("Spearman", TOWN - 1),
        ("Tank", TOWN + 1),
        ("Spearman", TOWN - 2 * w),
        ("Horseman", TOWN + w),
    ];
    let [x, y] = middle(TOWN);
    for (times, name) in [(5.5, "skyline"), (1., "today")] {
        let mut board = city(&gpu, times, &army);
        for (view, zoom, lean, turn) in [
            ("normal", 1.25, 50., 0.),
            ("near", 2.4, 50., 0.),
            ("low", 1.25, 25., 0.),
            ("behind", 1.25, 50., 150.),
            ("above", 1.25, 90., 0.),
        ] {
            board
                .set_view([x, y - 25.], zoom, lean, turn, [480., 360.])
                .unwrap();
            pose(&mut board, &army);
            gpu.picture(&mut board, [960, 720])
                .save(folder.join(format!("{name}-{view}.png")))
                .unwrap();
            board.pose_units(&[]);
            gpu.picture(&mut board, [960, 720])
                .save(folder.join(format!("{name}-{view}-empty.png")))
                .unwrap();
        }
    }
}
