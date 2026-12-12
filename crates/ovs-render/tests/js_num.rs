use ovs_render::js::{js_num, js_round};

#[test]
fn matches_javascript_number_to_string() {
    let cases: &[(f64, &str)] = &[
        (0.0, "0"),
        (-0.0, "0"),
        (1.0, "1"),
        (-6.0, "-6"),
        (0.5, "0.5"),
        (1.0000000000000002, "1.0000000000000002"),
        (1e-7, "1e-7"),
        (1.5e-7, "1.5e-7"),
        (0.000001, "0.000001"),
        (0.0000012, "0.0000012"),
        (1e21, "1e+21"),
        (1.5e21, "1.5e+21"),
        (1e20, "100000000000000000000"),
        (123456789012345680000.0, "123456789012345680000"),
        (123456.789, "123456.789"),
        (29.97, "29.97"),
        (1.570797, "1.570797"),
        (0.1 + 0.2, "0.30000000000000004"),
        (-1.5e-9, "-1.5e-9"),
        (5e-324, "5e-324"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (4.35, "4.35"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
    ];
    for (n, want) in cases {
        assert_eq!(js_num(*n), *want, "{n:e}");
    }
}

#[test]
fn js_round_rounds_half_toward_positive_infinity() {
    assert_eq!(js_round(2.5), 3.0);
    assert_eq!(js_round(-2.5), -2.0);
    assert_eq!(js_round(0.49999999999999994), 0.0);
    assert_eq!(js_round(-0.2), 0.0);
    assert_eq!(js_round(1.4999999), 1.0);
    assert_eq!(js_round(1e300), 1e300);
}
