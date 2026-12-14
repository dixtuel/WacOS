pub fn add_months(year: u16, month: u16, day: u16, months: u16) -> (u16, u16, u16) {
    if !(1..=12).contains(&month) {
        return (year, month, day); // mês inválido: não calcula em cima de dado quebrado
    }
    let index = month - 1 + months;
    let year = year + index / 12;
    let month = index % 12 + 1;
    let days = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (year, month, day.min(days))
}

#[cfg(test)]
mod tests {
    use super::add_months;

    #[test]
    fn month_end() {
        assert_eq!(add_months(2026, 1, 31, 1), (2026, 2, 28));
        assert_eq!(add_months(2028, 1, 31, 1), (2028, 2, 29));
        assert_eq!(add_months(2026, 3, 31, 1), (2026, 4, 30));
    }

    #[test]
    fn year_end() {
        assert_eq!(add_months(2026, 12, 31, 1), (2027, 1, 31));
        assert_eq!(add_months(2026, 6, 15, 12), (2027, 6, 15));
    }

    #[test]
    fn leap_day() {
        assert_eq!(add_months(2028, 2, 29, 12), (2029, 2, 28));
        assert_eq!(add_months(2096, 2, 29, 48), (2100, 2, 28));
        assert_eq!(add_months(2396, 2, 29, 48), (2400, 2, 29));
    }
}
