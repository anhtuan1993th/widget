//! Vietnamese Lunar Calendar (Hồ Ngọc Đức astronomical algorithm).

use std::f64::consts::PI;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

const CAN: [&str; 10] = [
    "Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ", "Canh", "Tân", "Nhâm", "Quý",
];
const CHI: [&str; 12] = [
    "Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi", "Thân", "Dậu", "Tuất", "Hợi",
];

const TIET_KHI: [&str; 24] = [
    "Xuân phân",
    "Thanh minh",
    "Cốc vũ",
    "Lập hạ",
    "Tiểu mãn",
    "Mang chủng",
    "Hạ chí",
    "Tiểu thử",
    "Đại thử",
    "Lập thu",
    "Xử thử",
    "Bạch lộ",
    "Thu phân",
    "Hàn lộ",
    "Sương giáng",
    "Lập đông",
    "Tiểu tuyết",
    "Đại tuyết",
    "Đông chí",
    "Tiểu hàn",
    "Đại hàn",
    "Lập xuân",
    "Vũ thủy",
    "Kinh trập",
];

const WEEKDAYS_UPPER: [&str; 7] = [
    "CHỦ NHẬT",
    "THỨ HAI",
    "THỨ BA",
    "THỨ TƯ",
    "THỨ NĂM",
    "THỨ SÁU",
    "THỨ BẢY",
];
const WEEKDAYS_SHORT: [&str; 7] = ["CN", "T2", "T3", "T4", "T5", "T6", "T7"];

#[derive(Debug, Clone)]
pub struct SolarDate {
    pub day: u16,
    pub month: u16,
    pub year: u16,
    pub weekday_upper: &'static str,
    pub weekday_short: &'static str,
}

#[derive(Debug, Clone)]
pub struct LunarDate {
    pub day: i32,
    pub month: i32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub year: i32,
    pub is_leap: bool,
    pub can_chi_year: String,
    pub can_chi_month: String,
    pub can_chi_day: String,
    pub can_chi_hour: String,
    pub tiet_khi: &'static str,
}

#[derive(Debug, Clone)]
pub struct FullDateInfo {
    pub solar: SolarDate,
    pub lunar: LunarDate,
}

pub fn jd_from_date(dd: i32, mm: i32, yy: i32) -> i32 {
    let a = (14 - mm).div_euclid(12);
    let y = yy + 4800 - a;
    let m = mm + 12 * a - 3;
    dd + (153 * m + 2).div_euclid(5) + 365 * y + y.div_euclid(4) - y.div_euclid(100)
        + y.div_euclid(400)
        - 32045
}

pub fn get_new_moon_day(k: i32, tz: f64) -> i32 {
    let kf = k as f64;
    let t = kf / 1236.85;
    let t2 = t * t;
    let t3 = t2 * t;
    let dr = PI / 180.0;

    let mut jd1 = 2415020.75933 + 29.53058868 * kf + 0.0001178 * t2 - 0.000000155 * t3;
    jd1 += 0.00033 * ((166.56 + 132.87 * t - 0.009173 * t2) * dr).sin();

    let m = 359.2242 + 29.10535608 * kf - 0.0000333 * t2 - 0.00000347 * t3;
    let mpr = 306.0253 + 385.81691806 * kf + 0.0107306 * t2 + 0.00001236 * t3;
    let f = 21.2964 + 390.67050646 * kf - 0.0016528 * t2 - 0.00000239 * t3;

    let mut c1 = (0.1734 - 0.000393 * t) * (m * dr).sin() + 0.0021 * (2.0 * dr * m).sin();
    c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (2.0 * dr * mpr).sin();
    c1 -= 0.0004 * (3.0 * dr * mpr).sin();
    c1 = c1 + 0.0104 * (2.0 * dr * f).sin() - 0.0051 * ((m + mpr) * dr).sin();
    c1 = c1 - 0.0074 * ((m - mpr) * dr).sin() + 0.0004 * ((2.0 * f + m) * dr).sin();
    c1 = c1 - 0.0004 * ((2.0 * f - m) * dr).sin() - 0.0006 * ((2.0 * f + mpr) * dr).sin();
    c1 = c1 + 0.0010 * ((2.0 * f - mpr) * dr).sin() + 0.0005 * ((2.0 * mpr + m) * dr).sin();

    let deltat = if t < -11.0 {
        0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t3 - 0.000000081 * t * t3
    } else {
        -0.000278 + 0.000265 * t + 0.000262 * t2
    };

    let jd_new = jd1 + c1 - deltat;
    (jd_new + 0.5 + tz / 24.0).floor() as i32
}

/// Sun longitude in radians [0, 2π) at local midnight starting day `jdn`.
pub fn sun_longitude_rad(jdn: i32, tz: f64) -> f64 {
    let t = (jdn as f64 - 2451545.5 - tz / 24.0) / 36525.0;
    let t2 = t * t;
    let dr = PI / 180.0;
    let m = 357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t * t2;
    let l0 = 280.46645 + 36000.76983 * t + 0.0003032 * t2;
    let mut dl = (1.914600 - 0.004817 * t - 0.000014 * t2) * (dr * m).sin();
    dl += (0.019993 - 0.000101 * t) * (dr * 2.0 * m).sin() + 0.000290 * (dr * 3.0 * m).sin();
    let l = (l0 + dl) * dr;
    l - (PI * 2.0) * (l / (PI * 2.0)).floor()
}

/// Major-term index 0..11 (30° sectors) used by the lunar month rules.
pub fn get_sun_longitude(jdn: i32, tz: f64) -> i32 {
    ((sun_longitude_rad(jdn, tz) / PI) * 6.0).floor() as i32
}

pub fn get_lunar_month_11(yy: i32, tz: f64) -> i32 {
    let off = (jd_from_date(31, 12, yy) - 2415021) as f64;
    let k = (off / 29.530588853).floor() as i32;
    let mut nm = get_new_moon_day(k, tz);
    if get_sun_longitude(nm, tz) >= 9 {
        nm = get_new_moon_day(k - 1, tz);
    }
    nm
}

pub fn get_leap_month_offset(a11: i32, tz: f64) -> i32 {
    let k = ((a11 as f64 - 2415021.076998695) / 29.530588853 + 0.5).floor() as i32;
    let mut i = 1;
    let mut arc = get_sun_longitude(get_new_moon_day(k + i, tz), tz);
    loop {
        let last = arc;
        i += 1;
        arc = get_sun_longitude(get_new_moon_day(k + i, tz), tz);
        if arc == last || i >= 14 {
            break;
        }
    }
    i - 1
}

pub fn convert_solar_to_lunar(
    dd: i32,
    mm: i32,
    yy: i32,
    tz: f64,
    current_hour: i32,
) -> LunarDate {
    let day_number = jd_from_date(dd, mm, yy);
    let k = ((day_number as f64 - 2415021.076998695) / 29.530588853).floor() as i32;
    let mut month_start = get_new_moon_day(k + 1, tz);
    if month_start > day_number {
        month_start = get_new_moon_day(k, tz);
    }

    let mut a11 = get_lunar_month_11(yy, tz);
    let mut b11 = a11;
    let mut lunar_year;
    if a11 >= month_start {
        lunar_year = yy;
        a11 = get_lunar_month_11(yy - 1, tz);
    } else {
        lunar_year = yy + 1;
        b11 = get_lunar_month_11(yy + 1, tz);
    }

    let lunar_day = day_number - month_start + 1;
    let diff = (month_start - a11).div_euclid(29);
    let mut is_leap = false;
    let mut lunar_month = diff + 11;

    if b11 - a11 > 365 {
        let leap_month_diff = get_leap_month_offset(a11, tz);
        if diff >= leap_month_diff {
            lunar_month = diff + 10;
            if diff == leap_month_diff {
                is_leap = true;
            }
        }
    }
    if lunar_month > 12 {
        lunar_month -= 12;
    }
    if lunar_month >= 11 && diff < 4 {
        lunar_year -= 1;
    }

    let can_year = CAN[(lunar_year + 6).rem_euclid(10) as usize];
    let chi_year = CHI[(lunar_year + 8).rem_euclid(12) as usize];
    let can_chi_year = format!("{can_year} {chi_year}");

    let can_day = CAN[(day_number + 9).rem_euclid(10) as usize];
    let chi_day = CHI[(day_number + 1).rem_euclid(12) as usize];
    let can_chi_day = format!("{can_day} {chi_day}");

    let can_month = CAN[(lunar_year * 12 + lunar_month + 3).rem_euclid(10) as usize];
    let chi_month = CHI[(lunar_month + 1).rem_euclid(12) as usize];
    let can_chi_month = format!("{can_month} {chi_month}");

    let chi_hour_idx = (current_hour + 1).div_euclid(2).rem_euclid(12);
    let chi_hour = CHI[chi_hour_idx as usize];
    let can_day_idx = (day_number + if current_hour == 23 { 1 } else { 0 } + 9).rem_euclid(10);
    let can_hour_idx = (can_day_idx * 2 + chi_hour_idx).rem_euclid(10);
    let can_hour = CAN[can_hour_idx as usize];
    let can_chi_hour = format!("{can_hour} {chi_hour}");

    let tiet_idx = (((sun_longitude_rad(day_number + 1, tz) / PI) * 12.0).floor() as i32)
        .rem_euclid(24) as usize;
    let tiet_khi = TIET_KHI[tiet_idx];

    LunarDate {
        day: lunar_day,
        month: lunar_month,
        year: lunar_year,
        is_leap,
        can_chi_year,
        can_chi_month,
        can_chi_day,
        can_chi_hour,
        tiet_khi,
    }
}

pub fn get_local_date_info() -> FullDateInfo {
    let st: SYSTEMTIME = unsafe { GetLocalTime() };
    let weekday_idx = (st.wDayOfWeek as usize).min(6);
    let lunar = convert_solar_to_lunar(
        st.wDay as i32,
        st.wMonth as i32,
        st.wYear as i32,
        7.0,
        st.wHour as i32,
    );

    FullDateInfo {
        solar: SolarDate {
            day: st.wDay,
            month: st.wMonth,
            year: st.wYear,
            weekday_upper: WEEKDAYS_UPPER[weekday_idx],
            weekday_short: WEEKDAYS_SHORT[weekday_idx],
        },
        lunar,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tet_and_lunar_dates() {
        let tet_2024 = convert_solar_to_lunar(10, 2, 2024, 7.0, 9);
        assert_eq!((tet_2024.day, tet_2024.month, tet_2024.year), (1, 1, 2024));
        assert!(!tet_2024.is_leap);
        assert_eq!(tet_2024.can_chi_year, "Giáp Thìn");

        let oct22_2024 = convert_solar_to_lunar(22, 10, 2024, 7.0, 15);
        assert_eq!(
            (oct22_2024.day, oct22_2024.month, oct22_2024.year),
            (20, 9, 2024)
        );
        assert_eq!(oct22_2024.can_chi_year, "Giáp Thìn");
        assert_eq!(oct22_2024.can_chi_day, "Kỷ Mùi");
        assert_eq!(oct22_2024.tiet_khi, "Hàn lộ");

        let tet_2025 = convert_solar_to_lunar(29, 1, 2025, 7.0, 9);
        assert_eq!((tet_2025.day, tet_2025.month, tet_2025.year), (1, 1, 2025));
        assert_eq!(tet_2025.can_chi_year, "Ất Tỵ");

        let leap_2025 = convert_solar_to_lunar(25, 7, 2025, 7.0, 9);
        assert_eq!((leap_2025.day, leap_2025.month, leap_2025.year), (1, 6, 2025));
        assert!(leap_2025.is_leap);

        let tet_2026 = convert_solar_to_lunar(17, 2, 2026, 7.0, 9);
        assert_eq!((tet_2026.day, tet_2026.month, tet_2026.year), (1, 1, 2026));
        assert_eq!(tet_2026.can_chi_year, "Bính Ngọ");

        let sep25_2026 = convert_solar_to_lunar(25, 9, 2026, 7.0, 21);
        assert_eq!(
            (sep25_2026.day, sep25_2026.month, sep25_2026.year),
            (15, 8, 2026)
        );
        assert_eq!(sep25_2026.can_chi_year, "Bính Ngọ");
    }

    #[test]
    fn hour_23_advances_day_stem() {
        let h22 = convert_solar_to_lunar(22, 10, 2024, 7.0, 22);
        let h23 = convert_solar_to_lunar(22, 10, 2024, 7.0, 23);
        assert_ne!(h22.can_chi_hour, h23.can_chi_hour);
        assert!(h23.can_chi_hour.ends_with("Tý"));
    }

    #[test]
    fn local_date_info_works() {
        let info = get_local_date_info();
        assert!(info.solar.year >= 2024);
        assert!((1..=30).contains(&info.lunar.day));
        assert!((1..=12).contains(&info.lunar.month));
    }
}
