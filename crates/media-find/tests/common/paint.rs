//! Simple drawn scenes, so the tests need no photographs. Each call varies the place,
//! size, colors and background.
pub const W: usize = 640;
pub const H: usize = 360;
type C = [u8; 3];
type P = (f32, f32);

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
    pub fn pick<T: Copy>(&mut self, list: &[T]) -> T {
        list[(self.next() * list.len() as f32) as usize]
    }
}

pub struct Canvas(pub Vec<u8>);
impl Canvas {
    pub fn new(top: C, bottom: C) -> Self {
        let mut c = Canvas(vec![0; W * H * 3]);
        c.fill(0., 1., top, bottom);
        c
    }
    /// A color blend from height a to b, as shares of the picture.
    pub fn fill(&mut self, a: f32, b: f32, top: C, bottom: C) {
        let (y0, y1) = ((a * H as f32) as usize, ((b * H as f32) as usize).min(H));
        for y in y0..y1 {
            let t = (y - y0) as f32 / (y1 - y0) as f32;
            for x in 0..W {
                for k in 0..3 {
                    self.0[(y * W + x) * 3 + k] = (top[k] as f32 * (1. - t) + bottom[k] as f32 * t) as u8;
                }
            }
        }
    }
    fn paint(&mut self, (x0, y0): P, (x1, y1): P, color: C, inside: impl Fn(f32, f32) -> bool) {
        for y in y0.max(0.) as usize..(y1.max(0.) as usize + 1).min(H) {
            for x in x0.max(0.) as usize..(x1.max(0.) as usize + 1).min(W) {
                let hit = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)].iter().filter(|o| inside(x as f32 + o.0, y as f32 + o.1)).count() as u32;
                for (k, own) in color.iter().enumerate() {
                    let p = &mut self.0[(y * W + x) * 3 + k];
                    *p = ((*p as u32 * (4 - hit) + *own as u32 * hit) / 4) as u8;
                }
            }
        }
    }
    pub fn oval(&mut self, (x, y): P, rx: f32, ry: f32, color: C) {
        self.paint((x - rx, y - ry), (x + rx, y + ry), color, |a, b| ((a - x) / rx).powi(2) + ((b - y) / ry).powi(2) <= 1.);
    }
    pub fn disc(&mut self, p: P, r: f32, color: C) {
        self.oval(p, r, r, color);
    }
    pub fn rect(&mut self, (x, y): P, w: f32, h: f32, color: C) {
        self.paint((x, y), (x + w, y + h), color, |a, b| a >= x && a < x + w && b >= y && b < y + h);
    }
    pub fn poly(&mut self, points: &[P], color: C) {
        let low = points.iter().fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.0), m.1.min(p.1)));
        let high = points.iter().fold((0f32, 0f32), |m, p| (m.0.max(p.0), m.1.max(p.1)));
        self.paint(low, high, color, |a, b| {
            let mut inside = false;
            for i in 0..points.len() {
                let (p, q) = (points[i], points[(i + 1) % points.len()]);
                if (p.1 > b) != (q.1 > b) && a < (q.0 - p.0) * (b - p.1) / (q.1 - p.1) + p.0 {
                    inside = !inside;
                }
            }
            inside
        });
    }
    pub fn line(&mut self, a: P, b: P, width: f32, color: C) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let size = (dx * dx + dy * dy).max(0.01);
        let half = width / 2.;
        self.paint((a.0.min(b.0) - half, a.1.min(b.1) - half), (a.0.max(b.0) + half, a.1.max(b.1) + half), color, |x, y| {
            let t = (((x - a.0) * dx + (y - a.1) * dy) / size).clamp(0., 1.);
            (x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2) <= half * half
        });
    }
    /// Part of a ring, angles in turns, clockwise from the right.
    pub fn arc(&mut self, (x, y): P, r: f32, width: f32, from: f32, to: f32, color: C) {
        self.paint((x - r - width, y - r - width), (x + r + width, y + r + width), color, |a, b| {
            let d = ((a - x).powi(2) + (b - y).powi(2)).sqrt();
            let turn = ((b - y).atan2(a - x) / std::f32::consts::TAU).rem_euclid(1.);
            (d - r).abs() <= width / 2. && turn >= from && turn <= to
        });
    }
}

const WHITE: C = [250, 250, 250];
const BLACK: C = [20, 20, 24];
const SKY: [(C, C); 3] = [([90, 160, 230], [200, 225, 245]), ([120, 180, 235], [235, 240, 245]), ([70, 130, 210], [170, 210, 240])];
const NIGHT: (C, C) = ([8, 10, 34], [28, 32, 70]);
const PLAIN: [C; 5] = [[245, 243, 238], [225, 232, 240], [250, 235, 200], [215, 235, 215], [235, 220, 235]];
const BRIGHT: [C; 6] = [[210, 40, 40], [30, 90, 200], [240, 180, 30], [30, 140, 70], [130, 60, 170], [240, 110, 30]];

fn at(o: P, s: f32, points: &[P]) -> Vec<P> {
    points.iter().map(|p| (o.0 + p.0 * s, o.1 + p.1 * s)).collect()
}
fn spin(o: P, r: f32, turn: f32) -> P {
    let a = turn * std::f32::consts::TAU;
    (o.0 + r * a.cos(), o.1 + r * a.sin())
}

/// Draw one subject. The names are also the descriptions used to search for it.
pub fn scene(name: &str, r: &mut Rng) -> Canvas {
    let s = r.range(0.8, 1.15);
    let o = (r.range(270., 370.), r.range(170., 190.));
    let (sky, plain) = (r.pick(&SKY), r.pick(&PLAIN));
    let bright = r.pick(&BRIGHT);
    let mut c = Canvas::new(sky.0, sky.1);
    let p = |x: f32, y: f32| (o.0 + x * s, o.1 + y * s);
    match name {
        "a sailboat on the sea" => {
            c.fill(0.62, 1., [30, 90, 160], [15, 50, 110]);
            c.poly(&at(o, s, &[(-90., 50.), (90., 50.), (60., 85.), (-65., 85.)]), r.pick(&[[120, 60, 30], [180, 30, 30], [40, 40, 60]]));
            c.line(p(0., 50.), p(0., -130.), 6., [80, 50, 30]);
            c.poly(&at(o, s, &[(6., -125.), (6., 40.), (85., 40.)]), WHITE);
            c.poly(&at(o, s, &[(-6., -100.), (-6., 40.), (-65., 40.)]), r.pick(&[WHITE, [230, 80, 60], [240, 220, 160]]));
        }
        "a snowman" => {
            c.fill(0.75, 1., [240, 245, 252], [215, 225, 240]);
            for (y, k) in [(75., 62.), (-15., 46.), (-85., 32.)] {
                c.disc(p(0., y), (k + 2.) * s, [170, 185, 205]);
                c.disc(p(0., y), k * s, WHITE);
            }
            for q in [(-11., -92.), (11., -92.), (0., -30.), (0., -10.), (0., 10.)] { c.disc(p(q.0, q.1), 4.5 * s, BLACK) }
            c.poly(&at(o, s, &[(0., -86.), (34., -78.), (0., -76.)]), [240, 130, 30]);
            c.rect(p(-26., -152.), 52. * s, 38. * s, BLACK);
            c.rect(p(-40., -116.), 80. * s, 7. * s, BLACK);
            c.line(p(-42., -20.), p(-95., -60.), 5., [90, 55, 30]);
            c.line(p(42., -20.), p(95., -60.), 5., [90, 55, 30]);
            for _ in 0..60 { c.disc((r.range(0., W as f32), r.range(0., H as f32)), 2.5, WHITE) }
        }
        "a traffic light" => {
            c.rect(p(-7., 90.), 14. * s, 200. * s, [60, 60, 64]);
            c.rect(p(-45., -130.), 90. * s, 225. * s, [38, 40, 42]);
            let lit = r.pick(&[0usize, 1, 2]);
            for (i, (on, off)) in [([255, 50, 40], [90, 25, 22]), ([255, 200, 40], [95, 78, 25]), ([50, 230, 90], [22, 82, 38])].into_iter().enumerate() {
                c.disc(p(0., -90. + 72. * i as f32), 29. * s, if i == lit { on } else { off });
            }
        }
        "a clock" => {
            c = Canvas::new(plain, plain);
            c.disc(o, 135. * s, bright);
            c.disc(o, 120. * s, WHITE);
            for i in 0..60 {
                let t = i as f32 / 60.;
                c.line(spin(o, 112. * s, t), spin(o, if i % 5 == 0 { 94. } else { 106. } * s, t), if i % 5 == 0 { 6. } else { 2. }, BLACK);
            }
            let (h, m) = (r.next(), r.next());
            c.line(o, spin(o, 58. * s, h), 9., BLACK);
            c.line(o, spin(o, 88. * s, m), 6., BLACK);
            c.disc(o, 8., BLACK);
        }
        "a chess board" => {
            c = Canvas::new([110, 80, 55], [90, 62, 42]);
            let k = 37. * s;
            let colors = r.pick(&[([240, 217, 181], [181, 136, 99]), ([238, 238, 210], [118, 150, 86]), (WHITE, BLACK)]);
            for i in 0..64 {
                let (x, y) = ((i % 8) as f32, (i / 8) as f32);
                c.rect((o.0 + (x - 4.) * k, o.1 + (y - 4.) * k), k, k, if (i % 8 + i / 8) % 2 == 0 { colors.0 } else { colors.1 });
            }
            for i in 0..32 {
                let (x, y) = ((i % 8) as f32, (i / 8) as f32);
                let q = (o.0 + (x - 3.5) * k, o.1 + (if y < 2. { y } else { y + 4. } - 3.5) * k);
                let color = if y < 2. { [40, 36, 34] } else { [252, 250, 240] };
                c.disc((q.0, q.1 - k * 0.15), k * 0.2, color);
                c.poly(&[(q.0, q.1 - k * 0.2), (q.0 + k * 0.28, q.1 + k * 0.36), (q.0 - k * 0.28, q.1 + k * 0.36)], color);
            }
        }
        "a house" => {
            c.fill(0.72, 1., [90, 160, 70], [60, 120, 50]);
            c.rect(p(-95., -30.), 190. * s, 125. * s, r.pick(&[[240, 225, 190], [220, 120, 90], [200, 215, 230]]));
            c.poly(&at(o, s, &[(-118., -30.), (118., -30.), (0., -120.)]), r.pick(&[[150, 50, 40], [90, 60, 50], [70, 80, 100]]));
            c.rect(p(-20., 30.), 40. * s, 65. * s, [100, 60, 35]);
            for x in [-75., 38.] {
                c.rect(p(x, -8.), 38. * s, 36. * s, WHITE);
                c.rect(p(x + 3., -5.), 32. * s, 30. * s, [130, 180, 220]);
                c.rect(p(x + 17., -5.), 4. * s, 30. * s, WHITE);
            }
            c.rect(p(50., -115.), 22. * s, 45. * s, [140, 70, 55]);
        }
        "a rainbow" => {
            c.fill(0.8, 1., [100, 170, 80], [70, 130, 60]);
            for (i, color) in [[230, 40, 40], [245, 140, 30], [250, 225, 50], [60, 180, 75], [50, 110, 220], [80, 50, 160], [150, 70, 190]].into_iter().enumerate() {
                c.arc((o.0, 300.), (230. - 15. * i as f32) * s, 16. * s, 0.5, 1., color);
            }
            for (x, y) in [(90., 290.), (120., 275.), (150., 290.), (500., 285.), (535., 272.), (560., 290.)] { c.oval((x, y), 34., 22., WHITE) }
        }
        "the moon in the night sky" => {
            c = Canvas::new(NIGHT.0, NIGHT.1);
            for _ in 0..90 { let k = r.range(0.8, 2.2); c.disc((r.range(0., W as f32), r.range(0., H as f32)), k, WHITE) }
            c.disc(o, 85. * s, [235, 232, 210]);
            for _ in 0..9 { let q = spin(o, r.range(5., 60.) * s, r.next()); let k = r.range(6., 15.); c.disc(q, k, [205, 202, 182]) }
        }
        "a smiley face" => {
            c = Canvas::new(plain, plain);
            c.disc(o, 125. * s, [60, 50, 20]);
            c.disc(o, 119. * s, [255, 215, 50]);
            for x in [-42., 42.] { c.oval(p(x, -35.), 13. * s, 22. * s, BLACK) }
            c.arc(p(0., 5.), 70. * s, 11. * s, 0.05, 0.45, BLACK);
        }
        "a hot air balloon" => {
            c.oval(p(0., -40.), 90. * s, 100. * s, bright);
            for (k, color) in [(60., [250, 240, 210]), (28., bright)] { c.oval(p(0., -40.), k * s, 100. * s, color) }
            c.poly(&at(o, s, &[(-62., 32.), (62., 32.), (20., 85.), (-20., 85.)]), bright);
            for x in [-18., 18.] { c.line(p(x, 84.), p(x * 0.9, 112.), 2.5, BLACK) }
            c.rect(p(-20., 110.), 40. * s, 30. * s, [130, 85, 45]);
            for _ in 0..4 { let q = (r.range(20., 620.), r.range(30., 330.)); if (q.0 - o.0).abs() > 150. { c.oval(q, 45., 15., WHITE); c.oval((q.0 + 22., q.1 - 10.), 26., 15., WHITE) } }
        }
        "a cactus in the desert" => {
            c = Canvas::new([250, 190, 110], [250, 225, 170]);
            c.disc((r.range(60., 580.), 70.), 34., [255, 240, 170]);
            c.fill(0.68, 1., [225, 180, 110], [200, 150, 85]);
            let g = [50, 130, 65];
            c.line(p(0., 110.), p(0., -100.), 46. * s, g);
            for (x, y) in [(-68., -45.), (68., -70.)] {
                c.line(p(x, y), p(x, y + 65.), 27. * s, g);
                c.line(p(x, y + 65.), p(0., y + 70.), 27. * s, g);
            }
            for x in [-12., 0., 12.] { c.line(p(x, 105.), p(x, -98.), 2., [35, 95, 48]) }
        }
        "a pizza" => {
            c = Canvas::new([150, 105, 70], [120, 82, 52]);
            c.disc(o, 145. * s, [200, 140, 70]);
            c.disc(o, 128. * s, [200, 60, 35]);
            c.disc(o, 122. * s, [250, 210, 110]);
            for i in 0..11 { let q = spin(o, if i < 7 { 90. } else { 38. } * s, i as f32 / if i < 7 { 7. } else { 4. } + 0.07); c.disc(q, 18. * s, [180, 40, 35]); c.disc(q, 14. * s, [205, 65, 50]) }
            for _ in 0..14 { let q = spin(o, r.range(10., 110.) * s, r.next()); c.oval(q, 8., 4., [50, 120, 50]) }
            for i in 0..4 { let t = i as f32 / 8.; c.line(spin(o, 144. * s, t), spin(o, 144. * s, t + 0.5), 2.5, [150, 90, 40]) }
        }
        "a red mushroom with white dots" => {
            c.fill(0.7, 1., [80, 140, 60], [50, 95, 40]);
            c.poly(&at(o, s, &[(-28., 0.), (28., 0.), (38., 115.), (-38., 115.)]), [245, 238, 220]);
            c.poly(&(0..=40).map(|i| { let q = spin((0., 0.), 1., 0.5 + i as f32 / 80.); p(q.0 * 125., q.1 * 115. + 12.) }).collect::<Vec<_>>(), [205, 30, 30]);
            for (x, y, k) in [(-70., -25., 15.), (-25., -65., 17.), (35., -45., 19.), (80., -12., 12.), (0., -15., 13.)] { c.disc(p(x, y), k * s, WHITE) }
        }
        "a fish" => {
            c = Canvas::new([40, 140, 190], [10, 60, 120]);
            let color = r.pick(&[[245, 130, 30], [240, 200, 40], [230, 80, 80]]);
            c.oval(o, 105. * s, 58. * s, color);
            c.poly(&at(o, s, &[(80., 0.), (160., -58.), (142., 0.), (160., 58.)]), color);
            c.poly(&at(o, s, &[(-25., -50.), (45., -48.), (35., -88.)]), color);
            c.disc(p(-62., -14.), 14. * s, WHITE);
            c.disc(p(-64., -14.), 7. * s, BLACK);
            c.arc(p(-60., 0.), 36. * s, 4., 0., 0.18, [150, 70, 20]);
            for _ in 0..12 { let q = (r.range(20., 620.), r.range(10., 340.)); let k = r.range(4., 11.); c.arc(q, k, 2., 0., 1., [190, 230, 245]) }
        }
        // Everything below is held back: it is only used to report results.
        "a red car" => {
            c.fill(0.7, 1., [95, 95, 100], [70, 70, 75]);
            let body = [205, 30, 35];
            c.poly(&at(o, s, &[(-150., 60.), (-150., 15.), (-95., 0.), (-55., -45.), (50., -45.), (95., 2.), (148., 14.), (150., 60.)]), body);
            c.poly(&at(o, s, &[(-78., 0.), (-48., -34.), (-6., -34.), (-6., 0.)]), [175, 210, 230]);
            c.poly(&at(o, s, &[(6., 0.), (6., -34.), (44., -34.), (76., 0.)]), [175, 210, 230]);
            for x in [-88., 88.] { c.disc(p(x, 60.), 31. * s, BLACK); c.disc(p(x, 60.), 15. * s, [190, 190, 195]) }
            c.disc(p(-144., 28.), 7., [255, 240, 170]);
        }
        "a lighthouse" => {
            c.fill(0.7, 1., [35, 95, 160], [20, 60, 115]);
            c.oval(p(0., 125.), 170., 45., [110, 105, 95]);
            c.poly(&at(o, s, &[(-24., -90.), (24., -90.), (42., 100.), (-42., 100.)]), WHITE);
            for y in [-55., 5., 65.] { let k = 24. + (y + 90.) * 0.095; c.poly(&at(o, s, &[(-k, y), (k, y), (k + 2.8, y + 30.), (-k - 2.8, y + 30.)]), [205, 40, 40]) }
            c.rect(p(-30., -98.), 60. * s, 9. * s, BLACK);
            c.rect(p(-17., -124.), 34. * s, 27. * s, [255, 235, 140]);
            c.poly(&at(o, s, &[(-24., -124.), (24., -124.), (0., -150.)]), [180, 30, 30]);
        }
        "a christmas tree" => {
            c = Canvas::new([235, 240, 248], [205, 218, 235]);
            c.rect(p(-14., 90.), 28. * s, 45. * s, [110, 70, 40]);
            for (y, k) in [(95., 105.), (35., 82.), (-25., 58.)] { c.poly(&at(o, s, &[(-k, y), (k, y), (0., y - 100.)]), [25, 110, 55]) }
            for _ in 0..22 { let y = r.range(-70., 88.); let x = r.range(-1., 1.) * (y + 125.) * 0.36; let b = r.pick(&BRIGHT); c.disc(p(x, y), 6.5 * s, b) }
            let star: Vec<P> = (0..10).map(|i| spin(p(0., -130.), if i % 2 == 0 { 20. } else { 8. } * s, i as f32 / 10. - 0.25)).collect();
            c.poly(&star, [255, 205, 40]);
        }
        "a sunflower" => {
            c.line(p(0., 0.), p(0., 200.), 12., [60, 130, 50]);
            c.oval(p(45., 125.), 45. * s, 17. * s, [70, 145, 60]);
            let n = 18;
            for i in 0..n { let t = i as f32 / n as f32; for k in 0..12 { c.disc(spin(p(0., -25.), (55. + 5. * k as f32) * s, t), (13. - (k as f32 - 5.).abs() * 1.6) * s, [250, 195, 25]) } }
            c.disc(p(0., -25.), 52. * s, [95, 58, 25]);
            for i in 0..70 { let t = i as f32 * 0.381_97; c.disc(spin(p(0., -25.), (i as f32 / 70.).sqrt() * 47. * s, t), 2.6, [55, 32, 14]) }
        }
        "an umbrella" => {
            c = Canvas::new([150, 165, 185], [185, 195, 208]);
            for _ in 0..70 { let q = (r.range(0., 640.), r.range(0., 350.)); c.line(q, (q.0 - 5., q.1 + 17.), 1.5, [215, 228, 242]) }
            c.poly(&(0..=40).map(|i| { let q = spin((0., 0.), 135., 0.5 + i as f32 / 80.); p(q.0, q.1 + 10.) }).collect::<Vec<_>>(), bright);
            for x in [-90., 0., 90.] { c.oval(p(x, 10.), 45. * s, 14. * s, [167, 180, 196]) }
            c.line(p(0., -125.), p(0., 115.), 6., [70, 50, 40]);
            c.arc(p(18., 115.), 18. * s, 6., 0., 0.5, [70, 50, 40]);
        }
        "piano keys" => {
            c = Canvas::new([30, 28, 30], [40, 36, 38]);
            let k = 44. * s;
            for i in 0..16 { c.rect((i as f32 * k + 1.5, 90.), k - 3., 260., [250, 248, 242]) }
            for i in 0..16 { if ![2, 6].contains(&(i % 7)) { c.rect(((i as f32 + 0.7) * k, 90.), k * 0.6, 155., [18, 18, 20]) } }
        }
        "a slice of watermelon" => {
            c = Canvas::new(plain, plain);
            for (k, color) in [(150., [40, 120, 55]), (138., [225, 240, 200]), (128., [230, 60, 70])] {
                c.poly(&(0..=40).map(|i| { let q = spin((0., 0.), k, i as f32 / 80.); p(q.0, q.1 - 55.) }).collect::<Vec<_>>(), color);
            }
            for (x, y) in [(-75., -30.), (-38., -28.), (0., -32.), (38., -28.), (75., -30.), (-55., 5.), (-18., 8.), (20., 8.), (56., 5.), (-22., 42.), (22., 42.)] { c.oval(p(x, y), 4.5 * s, 8. * s, BLACK) }
        }
        "fireworks at night" => {
            c = Canvas::new([5, 6, 22], [18, 18, 48]);
            for _ in 0..5 {
                let (q, k, color) = ((r.range(80., 560.), r.range(60., 210.)), r.range(45., 95.), r.pick(&[[255, 90, 80], [255, 210, 90], [110, 200, 255], [190, 130, 255], [130, 255, 150]]));
                for i in 0..26 { let t = i as f32 / 26.; for j in 3..12 { c.disc(spin(q, k * j as f32 / 11., t), 1. + j as f32 * 0.14, color) } }
            }
            for i in 0..16 { let h = r.range(20., 70.); c.rect((i as f32 * 40., 360. - h), 38., h, [10, 10, 16]) }
        }
        "a ladybug" => {
            c = Canvas::new([120, 180, 80], [85, 145, 55]);
            for i in 0..3 { let y = -45. + 45. * i as f32; c.line(p(-125., y - 12.), p(125., y + 12.), 6., BLACK) }
            c.disc(p(0., -88.), 42. * s, BLACK);
            c.oval(o, 98. * s, 105. * s, [215, 35, 30]);
            c.line(p(0., -104.), p(0., 104.), 5., BLACK);
            for (x, y) in [(-48., -45.), (48., -45.), (-55., 18.), (55., 18.), (-32., 66.), (32., 66.)] { c.disc(p(x, y), 16. * s, BLACK) }
            for x in [-17., 17.] { c.disc(p(x, -100.), 7. * s, WHITE) }
        }
        "a rocket in space" => {
            c = Canvas::new([10, 10, 32], [30, 18, 60]);
            for _ in 0..80 { let k = r.range(0.7, 2.); c.disc((r.range(0., 640.), r.range(0., 360.)), k, WHITE) }
            c.poly(&at(o, s, &[(-26., 78.), (26., 78.), (0., 150.)]), [255, 150, 30]);
            c.poly(&at(o, s, &[(-13., 78.), (13., 78.), (0., 118.)]), [255, 230, 110]);
            c.poly(&at(o, s, &[(-38., 20.), (-80., 85.), (-34., 72.)]), bright);
            c.poly(&at(o, s, &[(38., 20.), (80., 85.), (34., 72.)]), bright);
            c.oval(p(0., 0.), 40. * s, 130. * s, [235, 238, 242]);
            c.rect(p(-36., 78.), 72. * s, 60. * s, [0, 0, 0]);
            c.poly(&at(o, s, &[(-26., 78.), (26., 78.), (0., 150.)]), [255, 150, 30]);
            c.disc(p(0., -35.), 19. * s, [70, 85, 110]);
            c.disc(p(0., -35.), 14. * s, [140, 200, 235]);
        }
        "a birthday cake with candles" => {
            c = Canvas::new(plain, plain);
            c.oval(p(0., 95.), 150. * s, 22. * s, [205, 210, 218]);
            c.rect(p(-105., 0.), 210. * s, 95. * s, [240, 170, 190]);
            c.rect(p(-105., 42.), 210. * s, 10. * s, WHITE);
            c.oval(p(0., 0.), 105. * s, 17. * s, [255, 235, 240]);
            for i in 0..7 { c.oval(p(-90. + 30. * i as f32, 8.), 16. * s, 17. * s, [255, 235, 240]) }
            for i in 0..5 { let x = -64. + 32. * i as f32; let b = r.pick(&BRIGHT); c.rect(p(x - 4., -58.), 8. * s, 56. * s, b); c.oval(p(x, -72.), 6. * s, 12. * s, [255, 180, 40]); c.oval(p(x, -69.), 3. * s, 6. * s, [255, 240, 150]) }
        }
        "a city skyline at night" => {
            c = Canvas::new([12, 14, 40], [50, 40, 85]);
            let mut x = -10.;
            while x < 640. {
                let (w, h) = (r.range(45., 80.), r.range(110., 290.));
                let y = 360. - h;
                c.rect((x, y), w, h, [22, 24, 38]);
                let mut wy = y + 12.;
                while wy < 350. { let mut wx = x + 8.; while wx < x + w - 12. { if r.next() < 0.55 { c.rect((wx, wy), 7., 9., [250, 215, 120]) } wx += 14.; } wy += 18.; }
                x += w + r.range(0., 6.);
            }
        }
        "an ice cream cone" => {
            c = Canvas::new(plain, plain);
            c.poly(&at(o, s, &[(-52., 0.), (52., 0.), (0., 150.)]), [220, 165, 95]);
            for i in 0..5 { let k = -40. + 20. * i as f32; c.line(p(k, 4.), p(k * 0.35 + 18., 95.), 2., [175, 120, 60]); c.line(p(k, 4.), p(k * 0.35 - 18., 95.), 2., [175, 120, 60]) }
            for (x, y, color) in [(-30., -25., [245, 165, 185]), (30., -25., [120, 75, 50]), (0., -70., [250, 240, 205])] { c.disc(p(x, y), 43. * s, color) }
            c.disc(p(0., -115.), 11. * s, [205, 25, 40]);
        }
        _ => panic!("no drawing of {name}"),
    }
    // Grain, so no two frames are identical.
    for v in &mut c.0 { *v = (*v as f32 + r.range(-4., 4.)).clamp(0., 255.) as u8 }
    c
}

pub const CHOOSING: [&str; 14] = ["a sailboat on the sea", "a snowman", "a traffic light", "a clock", "a chess board", "a house", "a rainbow",
    "the moon in the night sky", "a smiley face", "a hot air balloon", "a cactus in the desert", "a pizza", "a red mushroom with white dots", "a fish"];
pub const REPORTING: [&str; 13] = ["a red car", "a lighthouse", "a christmas tree", "a sunflower", "an umbrella", "piano keys", "a slice of watermelon",
    "fireworks at night", "a ladybug", "a rocket in space", "a birthday cake with candles", "a city skyline at night", "an ice cream cone"];
