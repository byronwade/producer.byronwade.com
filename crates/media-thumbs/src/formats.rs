//! Sizes, file limits, and the parts of a picture that a site covers or crops. The covered parts
//! are measured by eye from how the sites look, and sites change, so they lean to the safe side.
use crate::{picture::Area, Result};

pub struct Format {
    pub name: &'static str,
    pub w: usize,
    pub h: usize,
    /// Largest file the site takes. YouTube's own limit is higher on some accounts.
    pub bytes: usize,
    /// Where a title may go, as shares of the picture.
    pub title: Area,
    /// Parts a site puts something over, or crops off, and what it is.
    pub covered: &'static [(Area, &'static str)],
}

/// How wide a thumbnail is beside a playing video, in pixels. The smallest common size.
pub const SMALL: usize = 168;

const fn area(x: f64, y: f64, w: f64, h: f64) -> Area {
    Area { x, y, w, h }
}

pub const ALL: [Format; 3] = [
    Format {
        name: "youtube", w: 1280, h: 720, bytes: 2_000_000, title: area(0.04, 0.06, 0.92, 0.87),
        covered: &[(area(0.71, 0.74, 0.29, 0.26), "the video length"), (area(0., 0.955, 1., 0.045), "the watched bar")],
    },
    Format {
        name: "vertical", w: 1080, h: 1920, bytes: 2_000_000, title: area(0.06, 0.135, 0.80, 0.625),
        covered: &[(area(0., 0., 1., 0.1), "the top bar"), (area(0., 0.78, 1., 0.22), "the caption and account name"), (area(0.87, 0.45, 0.13, 0.55), "the like and share buttons")],
    },
    Format {
        name: "square", w: 1080, h: 1080, bytes: 2_000_000, title: area(0.135, 0.06, 0.73, 0.88),
        covered: &[(area(0., 0., 0.125, 1.), "the crop on a profile page"), (area(0.875, 0., 0.125, 1.), "the crop on a profile page")],
    },
];

pub fn find(name: &str) -> Result<&'static Format> {
    ALL.iter().find(|f| f.name == name).ok_or_else(|| "Formats are youtube, vertical and square".into())
}
