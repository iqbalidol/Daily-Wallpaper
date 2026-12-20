//! Tiny helper: report size and mean brightness of a PNG, so we can tell a
//! real screenshot from a blank one without looking at it.
fn main() {
    let mut args = std::env::args().skip(1);
    let mut mode = "bands".to_string();
    let mut path = None;
    for a in args.by_ref() {
        if a == "--crop" {
            mode = "crop".to_string();
        } else if a == "--grid" {
            mode = "grid".to_string();
        } else if a == "--both" {
            mode = "both".to_string();
        } else {
            path = Some(a);
        }
    }
    let path = path.expect("usage: imgstat [--crop|--both] <image>");
    let img = image::open(&path).expect("could not open image").to_rgba8();
    let (w, h) = (img.width(), img.height());
    let mut sum = [0u64; 3];
    let mut distinct = std::collections::HashSet::new();
    for p in img.pixels().step_by(7) {
        sum[0] += p[0] as u64;
        sum[1] += p[1] as u64;
        sum[2] += p[2] as u64;
        distinct.insert((p[0], p[1], p[2]));
    }
    let n = (img.pixels().len() + 6) / 7;
    println!(
        "{}x{} mean=({},{},{}) distinct~{}",
        w,
        h,
        sum[0] / n as u64,
        sum[1] / n as u64,
        sum[2] / n as u64,
        distinct.len()
    );
    // brightness profile of 6 horizontal bands (top -> bottom)
    let band = h / 6;
    for b in 0..6 {
        let mut s = 0u64;
        let mut c = 0u64;
        for y in (b * band..((b + 1) * band).min(h)).step_by(3) {
            for x in (0..w).step_by(3) {
                let p = img.get_pixel(x, y);
                s += (p[0] as u64 + p[1] as u64 + p[2] as u64) / 3;
                c += 1;
            }
        }
        print!(" band{}={}", b, s / c.max(1));
    }
    println!();

    if mode == "crop" || mode == "both" {
        // centre crop, saved next to the input as <name>.crop.png
        let cw = w / 2;
        let ch = h / 2;
        let x0 = (w - cw) / 2;
        let y0 = (h - ch) / 2;
        let mut out = image::RgbaImage::new(cw as u32, ch as u32);
        for y in 0..ch {
            for x in 0..cw {
                out.put_pixel(x as u32, y as u32, *img.get_pixel((x0 + x) as u32, (y0 + y) as u32));
            }
        }
        let out_path = format!("{path}.crop.png");
        out.save(&out_path).expect("could not save crop");
        println!("saved {out_path}");
    }

    if mode == "grid" || mode == "both" {
        // 6x6 brightness grid + coarse colour word per cell
        let gw = 6;
        let gh = 6;
        for gy in 0..gh {
            for gx in 0..gw {
                let mut s = [0u64; 3];
                let mut c = 0u64;
                let x0 = gx * w / gw;
                let x1 = ((gx + 1) * w / gw).min(w);
                let y0 = gy * h / gh;
                let y1 = ((gy + 1) * h / gh).min(h);
                for y in (y0..y1).step_by(2) {
                    for x in (x0..x1).step_by(2) {
                        let p = img.get_pixel(x as u32, y as u32);
                        s[0] += p[0] as u64;
                        s[1] += p[1] as u64;
                        s[2] += p[2] as u64;
                        c += 1;
                    }
                }
                let r = (s[0] / c.max(1)) as u32;
                let g = (s[1] / c.max(1)) as u32;
                let b = (s[2] / c.max(1)) as u32;
                let word = if r > 220 && g > 220 && b > 220 {
                    "WHT"
                } else if r > 180 && g > 180 && b > 180 {
                    "lgt"
                } else if r < 60 && g < 60 && b < 60 {
                    "BLK"
                } else if r < 120 && g < 120 && b < 120 {
                    "drk"
                } else if r > g && r > b {
                    "RED"
                } else if b > r && b > g {
                    "BLU"
                } else if g > r && g > b {
                    "GRN"
                } else {
                    "mid"
                };
                print!(" {:>3}/{:>3}", (r + g + b) / 3, word);
            }
            println!();
        }
    }
}
