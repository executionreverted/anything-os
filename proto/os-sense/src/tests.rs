use crate::*;
use chrono::NaiveDate;

/// Friday 2026-12-04 10:00.
fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 4).unwrap().and_hms_opt(10, 0, 0).unwrap()
}

fn all(text: &str) -> Vec<Entity> {
    detect(text, now())
}

fn one(text: &str, kind: Kind) -> Entity {
    let v = all(text);
    v.iter()
        .find(|e| e.kind == kind)
        .cloned()
        .unwrap_or_else(|| panic!("no {kind:?} in {text:?}, got {v:?}"))
}

fn txt(text: &str, kind: Kind) -> String {
    match one(text, kind).value {
        Value::Text(s) => s,
        other => panic!("not text: {other:?}"),
    }
}

fn kinds(text: &str) -> Vec<Kind> {
    all(text).iter().map(|e| e.kind).collect()
}

fn has(text: &str, kind: Kind) -> bool {
    kinds(text).contains(&kind)
}

fn amount(text: &str) -> (f64, String) {
    match one(text, Kind::Amount).value {
        Value::Amount { amount, currency } => (amount, currency),
        other => panic!("not amount: {other:?}"),
    }
}

// ---- dates ----

#[test]
fn en_tomorrow_3pm() {
    let e = one("see you tomorrow 3pm ok", Kind::DateTime);
    assert_eq!(e.value, Value::Text("2026-12-05T15:00".into()));
    assert_eq!(e.text, "tomorrow 3pm");
    assert_eq!(&"see you tomorrow 3pm ok"[e.span.clone()], "tomorrow 3pm");
}

#[test]
fn en_next_friday_is_strictly_after_today() {
    assert_eq!(txt("next friday", Kind::RelativeDay), "2026-12-11");
}

#[test]
fn en_plain_weekday_includes_today() {
    assert_eq!(txt("on friday", Kind::RelativeDay), "2026-12-04");
    assert_eq!(txt("on monday", Kind::RelativeDay), "2026-12-07");
}

#[test]
fn a_bare_weekday_in_a_title_is_not_a_date() {
    for t in ["Agenda for Friday", "friday", "Friday notes", "Pazartesi toplantı notları", "cuma"] {
        assert!(!kinds(t).iter().any(|k| matches!(k, Kind::RelativeDay | Kind::Date | Kind::DateTime)), "{t}");
    }
    assert_eq!(txt("by friday", Kind::RelativeDay), "2026-12-04");
    assert_eq!(txt("cuma günü", Kind::RelativeDay), "2026-12-04");
    assert_eq!(txt("friday 5pm", Kind::DateTime), "2026-12-04T17:00");
    assert_eq!(txt("this friday", Kind::RelativeDay), "2026-12-04");
}

#[test]
fn en_today_yesterday_day_after() {
    assert_eq!(txt("today", Kind::RelativeDay), "2026-12-04");
    assert_eq!(txt("yesterday", Kind::RelativeDay), "2026-12-03");
    assert_eq!(txt("the day after tomorrow", Kind::RelativeDay), "2026-12-06");
}

#[test]
fn en_in_n_days_weeks() {
    assert_eq!(txt("in 3 days", Kind::RelativeDay), "2026-12-07");
    assert_eq!(txt("in 2 weeks", Kind::RelativeDay), "2026-12-18");
}

#[test]
fn tr_5_aralik() {
    assert_eq!(txt("5 Aralık", Kind::Date), "2026-12-05");
}

#[test]
fn tr_year_less_past_date_rolls_to_next_year() {
    assert_eq!(txt("3 Mart", Kind::Date), "2027-03-03");
}

#[test]
fn tr_5_aralik_with_time() {
    assert_eq!(txt("5 Aralık saat 14:30", Kind::DateTime), "2026-12-05T14:30");
}

#[test]
fn tr_yarin_1500() {
    assert_eq!(txt("yarın 15:00", Kind::DateTime), "2026-12-05T15:00");
}

#[test]
fn tr_yarin_saat_only_hour() {
    assert_eq!(txt("yarın saat 9 toplantı", Kind::DateTime), "2026-12-05T09:00");
}

#[test]
fn tr_bugun_dun_obur_gun() {
    assert_eq!(txt("bugün", Kind::RelativeDay), "2026-12-04");
    assert_eq!(txt("dün", Kind::RelativeDay), "2026-12-03");
    assert_eq!(txt("öbür gün", Kind::RelativeDay), "2026-12-06");
}

#[test]
fn tr_pazartesi_and_haftaya_sali() {
    assert_eq!(txt("pazartesi günü", Kind::RelativeDay), "2026-12-07");
    assert_eq!(txt("haftaya salı", Kind::RelativeDay), "2026-12-08");
    assert_eq!(txt("gelecek cuma", Kind::RelativeDay), "2026-12-11");
    assert_eq!(txt("bu cuma", Kind::RelativeDay), "2026-12-04");
}

#[test]
fn tr_n_gun_sonra() {
    assert_eq!(txt("3 gün sonra", Kind::RelativeDay), "2026-12-07");
    assert_eq!(txt("2 hafta sonra", Kind::RelativeDay), "2026-12-18");
}

#[test]
fn dotted_date_tr() {
    assert_eq!(txt("12.12.2026", Kind::Date), "2026-12-12");
}

#[test]
fn slash_date_and_us_fallback() {
    assert_eq!(txt("05/12/2026", Kind::Date), "2026-12-05");
    assert_eq!(txt("12/25/2026", Kind::Date), "2026-12-25");
}

#[test]
fn iso_date_and_datetime() {
    assert_eq!(txt("2026-12-24", Kind::Date), "2026-12-24");
    assert_eq!(txt("2026-12-24T18:45:00Z", Kind::DateTime), "2026-12-24T18:45");
    assert_eq!(txt("2026-12-24 18:45", Kind::DateTime), "2026-12-24T18:45");
}

#[test]
fn invalid_dates_rejected() {
    assert!(!has("2026-13-45", Kind::Date));
    assert!(!has("31.02.2026", Kind::Date));
}

#[test]
fn en_month_names() {
    assert_eq!(txt("December 24, 2027", Kind::Date), "2027-12-24");
    assert_eq!(txt("24 Dec 2026", Kind::Date), "2026-12-24");
    assert_eq!(txt("Dec 9th", Kind::Date), "2026-12-09");
    assert_eq!(txt("the 9th of December", Kind::Date), "2026-12-09");
}

#[test]
fn en_friday_at_5pm() {
    assert_eq!(txt("next friday at 5pm", Kind::DateTime), "2026-12-11T17:00");
}

#[test]
fn standalone_times() {
    assert_eq!(txt("meet at 3:30 pm", Kind::Time), "15:30");
    assert_eq!(txt("toplantı 09:45", Kind::Time), "09:45");
    assert_eq!(txt("12am", Kind::Time), "00:00");
    assert_eq!(txt("12 pm", Kind::Time), "12:00");
}

#[test]
fn no_false_time_in_plain_numbers() {
    assert!(!has("I have 3 apples and 25 pears", Kind::Time));
    assert!(!has("version 1.2.3", Kind::Date));
}

// ---- OTP ----

#[test]
fn otp_en() {
    let e = one("Your verification code is 482913. Do not share it.", Kind::Otp);
    assert_eq!(e.value, Value::Text("482913".into()));
    assert_eq!(e.text, "482913");
}

#[test]
fn otp_tr() {
    assert_eq!(txt("Doğrulama kodunuz: 7391", Kind::Otp), "7391");
    assert_eq!(txt("Tek kullanımlık şifreniz 55 not 123456", Kind::Otp), "123456");
}

#[test]
fn otp_number_before_keyword_and_split_form() {
    assert_eq!(txt("123456 is your OTP", Kind::Otp), "123456");
    assert_eq!(txt("Your code: 123-456", Kind::Otp), "123456");
}

#[test]
fn otp_needs_keyword() {
    assert!(!has("Order 482913 shipped", Kind::Otp));
    assert!(!has("code review on 2026-12-24", Kind::Otp));
}

#[test]
fn otp_not_an_amount() {
    let v = all("kod hatası 1500 TL");
    assert!(v.iter().all(|e| e.kind != Kind::Otp), "{v:?}");
}

// ---- url / email / phone ----

#[test]
fn url_basic_and_trailing_punct() {
    let e = one("see https://example.com/a?b=1&c=2, thanks", Kind::Url);
    assert_eq!(e.value, Value::Text("https://example.com/a?b=1&c=2".into()));
    assert_eq!(txt("(https://en.wikipedia.org/wiki/Rust_(language))", Kind::Url), "https://en.wikipedia.org/wiki/Rust_(language)");
    assert_eq!(txt("go to www.example.org.", Kind::Url), "https://www.example.org");
}

#[test]
fn email_basic() {
    let e = one("mail ayse.yilmaz+tag@mail.example.com.tr now", Kind::Email);
    assert_eq!(e.value, Value::Text("ayse.yilmaz+tag@mail.example.com.tr".into()));
    assert!(!has("mail ayse@www.example.com", Kind::Url));
}

#[test]
fn phone_tr_formats() {
    assert_eq!(txt("+90 532 123 45 67", Kind::Phone), "+905321234567");
    assert_eq!(txt("Ara: 0532 123 45 67 lütfen", Kind::Phone), "+905321234567");
    assert_eq!(txt("0 (212) 555 12 34", Kind::Phone), "+902125551234");
    assert_eq!(txt("5321234567", Kind::Phone), "+905321234567");
}

#[test]
fn phone_international() {
    assert_eq!(txt("call +1 (555) 123-4567 today", Kind::Phone), "+15551234567");
    assert_eq!(txt("+44 20 7946 0958", Kind::Phone), "+442079460958");
}

#[test]
fn phone_not_dates_or_short_numbers() {
    assert!(!has("12.12.2026", Kind::Phone));
    assert!(!has("2026-12-24 18:45", Kind::Phone));
    assert!(!has("call 555-1234", Kind::Phone));
}

// ---- iban / card ----

#[test]
fn iban_tr_valid() {
    let e = one("IBAN: TR33 0006 1005 1978 6457 8413 26 gönder", Kind::Iban);
    assert_eq!(e.value, Value::Text("TR330006100519786457841326".into()));
    assert_eq!(e.text, "TR33 0006 1005 1978 6457 8413 26");
}

#[test]
fn iban_de_valid_and_checksum_failure() {
    assert_eq!(txt("DE89370400440532013000", Kind::Iban), "DE89370400440532013000");
    assert!(!has("DE89370400440532013001", Kind::Iban));
    assert!(!has("TR33 0006 1005 1978 6457 8413 27", Kind::Iban));
}

#[test]
fn card_is_masked_and_value_withheld() {
    let e = one("pay with 4111 1111 1111 1111 now", Kind::Card);
    assert!(e.sensitive);
    assert_eq!(e.value, Value::Masked);
    assert_eq!(e.text, "**** **** **** 1111");
    assert!(!format!("{e:?}").contains("4111"));
    assert_eq!(e.span, 9..28);
}

#[test]
fn card_luhn_required() {
    assert!(!has("4111 1111 1111 1112", Kind::Card));
    assert!(has("5555-5555-5555-4444", Kind::Card));
}

// ---- amounts ----

#[test]
fn amount_tr_thousands() {
    assert_eq!(amount("Tutar: 1.250,50 TL"), (1250.5, "TRY".into()));
}

#[test]
fn amount_symbols() {
    assert_eq!(amount("$12.99"), (12.99, "USD".into()));
    assert_eq!(amount("₺99"), (99.0, "TRY".into()));
    assert_eq!(amount("€1,250.75"), (1250.75, "EUR".into()));
    assert_eq!(amount("100€"), (100.0, "EUR".into()));
}

#[test]
fn amount_codes_and_words() {
    assert_eq!(amount("USD 45"), (45.0, "USD".into()));
    assert_eq!(amount("12,5 EUR"), (12.5, "EUR".into()));
    assert_eq!(amount("500 TRY"), (500.0, "TRY".into()));
    assert_eq!(amount("20 dolar"), (20.0, "USD".into()));
    assert_eq!(amount("1.250 TL"), (1250.0, "TRY".into()));
}

#[test]
fn amount_requires_currency() {
    assert!(!has("I have 1250 apples", Kind::Amount));
    assert!(!has("try 5 times", Kind::Amount));
}

// ---- tracking / flight ----

#[test]
fn tracking_ups_certain() {
    let e = one("UPS: 1Z999AA10123456784 shipped", Kind::Tracking);
    assert!(!e.guess);
    assert_eq!(e.value, Value::Tracking { carrier: "ups".into(), number: "1Z999AA10123456784".into() });
}

#[test]
fn tracking_tr_carriers_are_guesses() {
    let e = one("Yurtiçi Kargo takip no: 123456789012", Kind::Tracking);
    assert!(e.guess);
    assert_eq!(e.value, Value::Tracking { carrier: "yurtici".into(), number: "123456789012".into() });
    let e = one("Aras Kargo gönderi kodunuz 1234567890123", Kind::Tracking);
    assert!(matches!(e.value, Value::Tracking { ref carrier, .. } if carrier == "aras"));
}

#[test]
fn tracking_digits_without_context_ignored() {
    assert!(!has("the number is 123456789012", Kind::Tracking));
}

#[test]
fn tracking_ptt_s10() {
    let e = one("RB123456789TR", Kind::Tracking);
    assert!(!e.guess);
}

#[test]
fn flight_numbers() {
    assert_eq!(txt("Flight TK1234 departs", Kind::Flight), "TK1234");
    assert_eq!(txt("BA 249 to London", Kind::Flight), "BA249");
    assert!(!has("TK123456", Kind::Flight));
    assert!(!has("tk1234", Kind::Flight));
}

// ---- path / color / math ----

#[test]
fn paths() {
    assert_eq!(txt("open ~/Documents/report.pdf please", Kind::Path), "~/Documents/report.pdf");
    assert_eq!(txt("see /etc/hosts.", Kind::Path), "/etc/hosts");
    assert_eq!(txt(r"C:\Users\Cnr\Desktop\notes.txt", Kind::Path), r"C:\Users\Cnr\Desktop\notes.txt");
    assert_eq!(txt("./src/main.rs", Kind::Path), "./src/main.rs");
}

#[test]
fn paths_not_false_positives() {
    assert!(!has("and/or either/or", Kind::Path));
    assert!(!has("12/12/2026", Kind::Path));
    assert!(!has("https://example.com/a/b", Kind::Path));
}

#[test]
fn colors() {
    assert_eq!(txt("bg #FF8800;", Kind::Color), "#ff8800");
    assert_eq!(txt("c: #0af", Kind::Color), "#00aaff");
    assert_eq!(txt("#11223344", Kind::Color), "#11223344");
    assert!(!has("fixes #123", Kind::Color));
    assert!(!has("#12345", Kind::Color));
}

#[test]
fn math_results() {
    assert_eq!(one("12*4+3", Kind::Math).value, Value::Number(51.0));
    assert_eq!(one("what is (2+3)*4 ?", Kind::Math).value, Value::Number(20.0));
    assert_eq!(one("2^10", Kind::Math).value, Value::Number(1024.0));
    assert_eq!(one("10 / 4", Kind::Math).value, Value::Number(2.5));
    assert_eq!(one("7 × 6", Kind::Math).value, Value::Number(42.0));
    assert_eq!(one("100 - 1", Kind::Math).value, Value::Number(99.0));
}

#[test]
fn math_not_dates_phones_ratios() {
    assert!(!has("2026-12-24", Kind::Math));
    assert!(!has("555-1234", Kind::Math));
    assert!(!has("open 24/7", Kind::Math));
    assert!(!has("12.12.2026", Kind::Math));
    assert!(!has("1/0", Kind::Math));
}

// ---- overlap / spans ----

#[test]
fn entities_do_not_overlap_and_are_sorted() {
    let t = "Kod 482913, tutar 1.250,50 TL, yarın 15:00, https://x.com/a, a@b.co, 12*4+3";
    let v = all(t);
    assert!(v.len() >= 6, "{v:?}");
    for w in v.windows(2) {
        assert!(w[0].span.end <= w[1].span.start);
    }
    for e in &v {
        assert_eq!(&t[e.span.clone()], e.text);
    }
}

#[test]
fn url_with_date_like_path_stays_one_url() {
    let v = all("https://blog.example.com/2026/12/24/post");
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].kind, Kind::Url);
}

#[test]
fn utf8_spans_are_byte_ranges() {
    let t = "Şu an çok güzel: yarın 15:00";
    let e = one(t, Kind::DateTime);
    assert_eq!(&t[e.span.clone()], "yarın 15:00");
}

#[test]
fn empty_and_plain_text() {
    assert!(all("").is_empty());
    assert!(all("just some ordinary words here").is_empty());
}

// ---- suggest ----

#[test]
fn suggest_maps_kinds_to_actions() {
    let ids = |t: &str, k: Kind| suggest(&one(t, k)).iter().map(|a| a.id).collect::<Vec<_>>();
    assert_eq!(ids("tomorrow 3pm", Kind::DateTime), ["add_to_calendar", "remind"]);
    assert_eq!(ids("meet at 15:30", Kind::Time), ["remind"]);
    assert_eq!(ids("code 1234", Kind::Otp), ["copy_code"]);
    assert_eq!(ids("https://a.com", Kind::Url), ["open_url"]);
    assert_eq!(ids("a@b.co", Kind::Email), ["email"]);
    assert_eq!(ids("+905321234567", Kind::Phone), ["call"]);
    assert_eq!(ids("$5", Kind::Amount), ["convert_currency"]);
    assert_eq!(ids("1Z999AA10123456784", Kind::Tracking), ["track_package"]);
    assert_eq!(ids("/etc/hosts", Kind::Path), ["open_path"]);
    assert_eq!(ids("2+2", Kind::Math), ["compute"]);
    assert!(suggest(&one("4111 1111 1111 1111", Kind::Card)).is_empty());
}

#[test]
fn suggest_label_keys_are_namespaced() {
    for t in ["tomorrow", "code 1234", "a@b.co", "2+2"] {
        for e in all(t) {
            for a in suggest(&e) {
                assert_eq!(a.label_key, format!("sense.action.{}", a.id));
            }
        }
    }
}

// ---- performance ----

#[test]
fn perf_2kb_under_bound() {
    let chunk = "Merhaba, yarın 15:00 toplantı. Kod: 482913. Tutar 1.250,50 TL. See https://example.com/a?b=1 or mail a@b.co. \
                 Call +90 532 123 45 67. TR33 0006 1005 1978 6457 8413 26. Flight TK1234, 12*4+3, ~/Docs/a.pdf #ff8800. ";
    let mut text = String::new();
    while text.len() < 2048 {
        text.push_str(chunk);
    }
    text.truncate(2048);
    while !text.is_char_boundary(text.len()) {
        text.pop();
    }
    let n = now();
    let _ = detect(&text, n); // warm up regex compilation
    let t0 = std::time::Instant::now();
    let mut total = 0;
    for _ in 0..1000 {
        total += detect(&text, n).len();
    }
    let per = t0.elapsed() / 1000;
    eprintln!("2KB detect: {per:?} per call, {} entities", total / 1000);
    assert!(total > 0);
    // Target is < 1 ms; the bound is generous so slow CI does not flake.
    let bound = if cfg!(debug_assertions) { 50 } else { 5 };
    assert!(per.as_millis() < bound, "too slow: {per:?}");
}
