//! Units for the launcher: "10 ft to m", "72 f in c", "3 gb to mb".

use crate::calc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Measure {
    Length,
    Weight,
    Volume,
    Area,
    Speed,
    Data,
    Time,
    Temperature,
}

/// What it measures, how it is written in the answer, how many of the basic
/// unit it is, and the words for it. Temperatures have a scale and a start.
type Unit = (Measure, &'static str, f64, &'static [&'static str]);

const UNITS: &[Unit] = {
    use Measure::*;
    &[
        (Length, "mm", 0.001, &["mm", "millimetre", "millimeter"]),
        (Length, "cm", 0.01, &["cm", "centimetre", "centimeter"]),
        (Length, "m", 1.0, &["m", "metre", "meter"]),
        (Length, "km", 1_000.0, &["km", "kilometre", "kilometer"]),
        (Length, "in", 0.0254, &["in", "inch", "inches", "\""]),
        (Length, "ft", 0.3048, &["ft", "foot", "feet", "'"]),
        (Length, "yd", 0.9144, &["yd", "yard"]),
        (Length, "mi", 1_609.344, &["mi", "mile"]),
        (Weight, "mg", 1e-6, &["mg", "milligram"]),
        (Weight, "g", 0.001, &["g", "gram"]),
        (Weight, "kg", 1.0, &["kg", "kilogram", "kilo"]),
        (Weight, "t", 1_000.0, &["t", "tonne"]),
        (Weight, "oz", 0.028_349_523_125, &["oz", "ounce"]),
        (Weight, "lb", 0.453_592_37, &["lb", "pound"]),
        (Weight, "st", 6.350_293_18, &["st", "stone"]),
        (Volume, "ml", 0.001, &["ml", "millilitre", "milliliter"]),
        (Volume, "cl", 0.01, &["cl", "centilitre", "centiliter"]),
        (Volume, "l", 1.0, &["l", "litre", "liter"]),
        (Volume, "UK pt", 0.568_261_25, &["uk pint", "pint", "pt"]),
        (Volume, "US pt", 0.473_176_473, &["us pint"]),
        (Volume, "UK gal", 4.546_09, &["uk gallon", "gallon", "gal"]),
        (Volume, "US gal", 3.785_411_784, &["us gallon"]),
        (
            Area,
            "m²",
            1.0,
            &["m2", "m²", "square metre", "square meter"],
        ),
        (
            Area,
            "ft²",
            0.092_903_04,
            &["ft2", "ft²", "square feet", "square foot"],
        ),
        (Area, "ha", 10_000.0, &["ha", "hectare"]),
        (Area, "acres", 4_046.856_422_4, &["acre"]),
        (Area, "km²", 1e6, &["km2", "km²"]),
        (Speed, "m/s", 1.0, &["m/s", "mps"]),
        (Speed, "km/h", 1.0 / 3.6, &["km/h", "kmh", "kph"]),
        (Speed, "mph", 0.447_04, &["mph", "mi/h"]),
        (Speed, "kn", 1_852.0 / 3_600.0, &["kn", "knot"]),
        (Data, "bytes", 1.0, &["b", "byte"]),
        (Data, "KB", 1e3, &["kb", "kilobyte"]),
        (Data, "MB", 1e6, &["mb", "megabyte"]),
        (Data, "GB", 1e9, &["gb", "gigabyte"]),
        (Data, "TB", 1e12, &["tb", "terabyte"]),
        (Data, "KiB", 1_024.0, &["kib"]),
        (Data, "MiB", 1_048_576.0, &["mib"]),
        (Data, "GiB", 1_073_741_824.0, &["gib"]),
        (Data, "TiB", 1_099_511_627_776.0, &["tib"]),
        (Time, "s", 1.0, &["s", "sec", "second"]),
        (Time, "min", 60.0, &["min", "minute"]),
        (Time, "h", 3_600.0, &["h", "hr", "hour"]),
        (Time, "days", 86_400.0, &["d", "day"]),
        (Time, "weeks", 604_800.0, &["week", "wk"]),
        (Temperature, "°C", 1.0, &["c", "°c", "celsius"]),
        (Temperature, "°F", 1.0, &["f", "°f", "fahrenheit"]),
        (Temperature, "K", 1.0, &["k", "kelvin"]),
    ]
};

fn unit(word: &str) -> Option<&'static Unit> {
    let word = word.trim();
    let named = |word: &str| UNITS.iter().find(|u| u.3.contains(&word));
    named(word).or_else(|| named(word.strip_suffix('s')?))
}

fn temperature(value: f64, from: &str, to: &str) -> f64 {
    let kelvin = match from {
        "°C" => value + 273.15,
        "°F" => (value + 459.67) / 1.8,
        _ => value,
    };
    match to {
        "°C" => kelvin - 273.15,
        "°F" => kelvin * 1.8 - 459.67,
        _ => kelvin,
    }
}

/// The question as it was understood, and the answer. `None` for anything that
/// is not a conversion.
pub fn convert(text: &str) -> Option<(String, String)> {
    let text = text.trim().to_lowercase();
    let (from, to) = text
        .rsplit_once(" to ")
        .or_else(|| text.rsplit_once(" in "))?;
    let from = from.trim();
    let end = from
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || "+-.".contains(*c)))
        .map(|(i, _)| i)?;
    let value: f64 = from[..end].parse().ok()?;
    let (from, to) = (unit(&from[end..])?, unit(to)?);
    if from.0 != to.0 {
        return None;
    }
    let answer = match from.0 {
        Measure::Temperature => temperature(value, from.1, to.1),
        _ => value * from.2 / to.2,
    };
    // Seven digits are plenty, and hide the noise of the factors.
    let answer: f64 = format!("{answer:.6e}").parse().ok()?;
    let answer = format!("{} {}", calc::format(answer), to.1);
    Some((format!("{value} {}", from.1), answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_convert_both_ways() {
        for (text, answer) in [
            ("10 ft to m", "3.048 m"),
            ("10ft in m", "3.048 m"),
            ("5 miles to km", "8.04672 km"),
            ("10 in in cm", "25.4 cm"),
            ("12 inches to feet", "1 ft"),
            ("72 F to C", "22.22222 °C"),
            ("-40 c to f", "-40 °F"),
            ("0 c in kelvin", "273.15 K"),
            ("1 gallon to l", "4.54609 l"),
            ("2 us gallons to litres", "7.570824 l"),
            ("3 gb to mb", "3000 MB"),
            ("1 GiB to MiB", "1024 MiB"),
            ("60 mph to km/h", "96.56064 km/h"),
            ("90 min to h", "1.5 h"),
        ] {
            let found = convert(text).map(|(_, answer)| answer);
            assert_eq!(found.as_deref(), Some(answer), "{text}");
        }
        assert_eq!(convert("1 pint to ml").unwrap().0, "1 UK pt");
    }

    #[test]
    fn searches_are_not_conversions() {
        for text in [
            "",
            "10 ft",
            "10 to m",
            "ft to m",
            "10 ft to kg",
            "guide to c",
            "5 ways to go",
            "1-2 m to cm",
            " to ",
            "2 é to m",
        ] {
            assert_eq!(convert(text), None, "{text}");
        }
    }
}
