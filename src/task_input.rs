//! Pure parsers for task editor input.
//!
//! Parse and format task editor values while keeping incomplete drafts editable.

use chrono::{Datelike, NaiveDate};

/// Parse an ISO date, `d/m`, `d/m/yyyy`, Portuguese day/month text, or relative day.
///
/// `d/m` and month-name forms use `today`'s year. Month names accept Portuguese
/// full names and common abbreviations, with or without `de` and accents.
///
/// # Examples
/// ```
/// # use chrono::NaiveDate;
/// # use daymark::task_input::parse_date;
/// let today = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
/// assert_eq!(parse_date("2026-03-08", today).unwrap().day(), 8);
/// assert_eq!(parse_date("8/3", today).unwrap().month(), 3);
/// assert_eq!(parse_date("8 de março", today).unwrap().day(), 8);
/// assert_eq!(parse_date("amanhã", today).unwrap().day(), 2);
/// ```
pub fn parse_date(text: &str, today: NaiveDate) -> Result<NaiveDate, String> {
    let text = text.trim().to_lowercase();
    match text.as_str() {
        "hoje" => return Ok(today),
        "amanhã" | "amanha" => {
            return today
                .succ_opt()
                .ok_or_else(|| "Data fora do intervalo suportado".to_string());
        }
        _ => {}
    }

    for (format, has_year) in [("%Y-%m-%d", true), ("%d/%m/%Y", true), ("%d/%m", false)] {
        if let Ok(date) = NaiveDate::parse_from_str(&text, format) {
            if has_year {
                return Ok(date);
            }
            return NaiveDate::from_ymd_opt(today.year(), date.month(), date.day())
                .ok_or_else(|| "Data inválida".to_string());
        }
    }

    if let Some((day, month)) = parse_portuguese_day_month(&text) {
        return NaiveDate::from_ymd_opt(today.year(), month, day)
            .ok_or_else(|| "Data inválida".to_string());
    }

    Err("Data inválida. Use AAAA-MM-DD, D/M, D/M/AAAA, dia e mês, hoje ou amanhã.".into())
}

/// Add date separators while the user types digits, and keep caret after same digit.
pub fn format_date_draft(text: &str, cursor: usize, today: NaiveDate) -> (String, usize) {
    let trimmed = text.trim();
    if matches!(trimmed, "hoje" | "amanhã" | "amanha") {
        if let Ok(date) = parse_date(trimmed, today) {
            let formatted = date.format("%d/%m/%Y").to_string();
            let cursor = if cursor >= text.chars().count() {
                formatted.chars().count()
            } else {
                cursor.min(formatted.chars().count())
            };
            return (formatted, cursor);
        }
    }

    let chars: Vec<char> = text.chars().collect();
    let is_numeric_date = !chars.is_empty()
        && chars.len() <= 10
        && chars
            .iter()
            .all(|character| character.is_ascii_digit() || *character == '/');
    if !is_numeric_date {
        return (text.to_string(), cursor.min(chars.len()));
    }

    let digits: Vec<char> = chars.iter().copied().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 8 {
        return (text.to_string(), cursor.min(chars.len()));
    }

    if text.contains('/') {
        let parts: Vec<&str> = text.split('/').collect();
        if parts.len() == 3 && parts[2].len() == 4 {
            if let Ok(date) = parse_date(text, today) {
                let normalized = date.format("%d/%m/%Y").to_string();
                let cursor = if cursor >= chars.len() {
                    normalized.chars().count()
                } else {
                    cursor.min(normalized.chars().count())
                };
                return (normalized, cursor);
            }
        }

        let mut formatted = text.to_string();
        let mut cursor = cursor.min(chars.len());
        if parts.len() == 2 && !parts[0].is_empty() && parts[0].len() <= 2 && parts[1].len() == 2 {
            formatted.push('/');
            if cursor == chars.len() {
                cursor += 1;
            }
        }
        return (formatted, cursor);
    }

    let digits_before_cursor = chars
        .iter()
        .take(cursor.min(chars.len()))
        .filter(|character| character.is_ascii_digit())
        .count();

    let mut formatted = String::new();
    let mut formatted_cursor = 0;
    for (index, digit) in digits.iter().enumerate() {
        formatted.push(*digit);
        if index + 1 == digits_before_cursor {
            formatted_cursor = formatted.chars().count();
        }
        if (index + 1 == 2 || index + 1 == 4) && index + 1 < digits.len().max(5) {
            formatted.push('/');
            if index + 1 == digits_before_cursor {
                formatted_cursor = formatted.chars().count();
            }
        }
    }

    if let Ok(date) = parse_date(&formatted, today) {
        if digits.len() == 8 {
            let normalized = date.format("%d/%m/%Y").to_string();
            return (
                normalized.clone(),
                formatted_cursor.min(normalized.chars().count()),
            );
        }
    }
    (formatted, formatted_cursor)
}

fn parse_portuguese_day_month(text: &str) -> Option<(u32, u32)> {
    let normalized = text.replace(" de ", " ");
    let mut parts = normalized.split_whitespace();
    let day = parts.next()?.parse::<u32>().ok()?;
    let month_name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let month_name = month_name.trim_end_matches('.');
    let month = match month_name {
        "jan" | "janeiro" => 1,
        "fev" | "fevereiro" => 2,
        "mar" | "março" | "marco" => 3,
        "abr" | "abril" => 4,
        "mai" | "maio" => 5,
        "jun" | "junho" => 6,
        "jul" | "julho" => 7,
        "ago" | "agosto" => 8,
        "set" | "setembro" => 9,
        "out" | "outubro" => 10,
        "nov" | "novembro" => 11,
        "dez" | "dezembro" => 12,
        _ => return None,
    };
    Some((day, month))
}

/// Normalize a 24-hour time to `HH:MM`.
///
/// Accepts hour-only (`9`), compact hour/minute (`930`, `0930`), and colon
/// forms (`9:30`, `09:30`).
///
/// # Examples
/// ```
/// # use daymark::task_input::normalize_time;
/// assert_eq!(normalize_time("9").unwrap(), "09:00");
/// assert_eq!(normalize_time("930").unwrap(), "09:30");
/// assert_eq!(normalize_time("9:30").unwrap(), "09:30");
/// ```
pub fn normalize_time(text: &str) -> Result<String, String> {
    let input = text.trim();
    let (hour, minute) = if let Some((hour, minute)) = input.split_once(':') {
        if minute.contains(':') || hour.is_empty() || minute.len() != 2 {
            return Err("Horário inválido. Use H, HMM ou HH:MM em formato 24 horas.".into());
        }
        (parse_digits(hour)?, parse_digits(minute)?)
    } else {
        if !input.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Horário inválido. Use H, HMM ou HH:MM em formato 24 horas.".into());
        }
        match input.len() {
            1 | 2 => (parse_digits(input)?, 0),
            3 => (parse_digits(&input[..1])?, parse_digits(&input[1..])?),
            4 => (parse_digits(&input[..2])?, parse_digits(&input[2..])?),
            _ => return Err("Horário inválido. Use H, HMM ou HH:MM em formato 24 horas.".into()),
        }
    };

    if hour > 23 || minute > 59 {
        return Err("Horário fora do intervalo de 24 horas".into());
    }
    Ok(format!("{hour:02}:{minute:02}"))
}

/// Add a colon to compact time input as soon as minutes begin.
pub fn format_time_draft(text: &str, cursor: usize) -> (String, usize) {
    let compact = text.bytes().all(|byte| byte.is_ascii_digit());
    let compact_three_digit_time =
        text.len() == 3 && text[..2].parse::<u8>().is_ok_and(|hour| hour > 23);
    if compact && (text.len() == 4 || compact_three_digit_time) {
        let split = text.len() - 2;
        let formatted = format!("{}:{}", &text[..split], &text[split..]);
        let digit_cursor = text.chars().take(cursor.min(text.chars().count())).count();
        let cursor = if digit_cursor <= split {
            digit_cursor
        } else {
            digit_cursor + 1
        };
        if let Ok(normalized) = normalize_time(&formatted) {
            let cursor = if digit_cursor == text.chars().count() {
                normalized.chars().count()
            } else {
                cursor.min(normalized.chars().count())
            };
            return (normalized, cursor);
        }
        return (formatted, cursor);
    }

    if let Ok(normalized) = normalize_time(text) {
        if text.contains(':')
            && text
                .rsplit(':')
                .next()
                .is_some_and(|minute| minute.len() == 2)
        {
            let cursor = if cursor >= text.chars().count() {
                normalized.chars().count()
            } else {
                cursor.min(normalized.chars().count())
            };
            return (normalized, cursor);
        }
    }
    (text.to_string(), cursor.min(text.chars().count()))
}

/// Parse a duration in minutes or `HhMm` notation. Result must be 5–720 minutes.
///
/// # Examples
/// ```
/// # use daymark::task_input::parse_duration;
/// assert_eq!(parse_duration("45").unwrap(), 45);
/// assert_eq!(parse_duration("1h30m").unwrap(), 90);
/// ```
pub fn parse_duration(text: &str) -> Result<u16, String> {
    let input = text.trim().to_lowercase();
    let minutes = if input.bytes().all(|byte| byte.is_ascii_digit()) {
        input
            .parse::<u16>()
            .map_err(|_| "Duração inválida".to_string())?
    } else {
        parse_hour_minute_duration(&input)?
    };

    if !(5..=720).contains(&minutes) {
        return Err("Duração deve estar entre 5 e 720 minutos".into());
    }
    Ok(minutes)
}

/// Normalize duration notation as soon as it becomes complete.
pub fn format_duration_draft(text: &str, cursor: usize) -> (String, usize) {
    if let Ok(minutes) = parse_duration(text) {
        if text.contains(['h', 'H', 'm', 'M']) {
            let formatted = minutes.to_string();
            let cursor = if cursor >= text.chars().count() {
                formatted.chars().count()
            } else {
                cursor.min(formatted.chars().count())
            };
            return (formatted, cursor);
        }
    }
    (text.to_string(), cursor.min(text.chars().count()))
}

fn parse_hour_minute_duration(input: &str) -> Result<u16, String> {
    let (hours, remainder) = if let Some((hours, remainder)) = input.split_once('h') {
        if hours.is_empty() || remainder.contains('h') {
            return Err("Duração inválida. Use minutos ou formato como 1h30m.".into());
        }
        (parse_digits(hours)?, remainder)
    } else {
        (0, input)
    };

    let minutes = if let Some(minutes) = remainder.strip_suffix('m') {
        if minutes.is_empty() {
            return Err("Duração inválida. Use minutos ou formato como 1h30m.".into());
        }
        parse_digits(minutes)?
    } else if hours == 0 {
        return Err("Duração inválida. Use minutos ou formato como 1h30m.".into());
    } else if remainder.is_empty() {
        0
    } else {
        return Err("Duração inválida. Use minutos ou formato como 1h30m.".into());
    };

    let total = u32::from(hours) * 60 + u32::from(minutes);
    u16::try_from(total).map_err(|_| "Duração fora do intervalo suportado".into())
}

fn parse_digits(text: &str) -> Result<u16, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Valor numérico inválido".into());
    }
    text.parse::<u16>()
        .map_err(|_| "Valor numérico inválido".into())
}
