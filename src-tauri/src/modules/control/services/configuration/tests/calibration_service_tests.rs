use super::CalibrationService;

#[test]
fn missing_motor_data_does_not_supply_default_positions() {
    let calibration = CalibrationService::create_default_calibration("sourccey", "example");
    assert!(calibration.motors.is_empty());
}

#[test]
fn nicknames_are_normalized_before_renaming_calibration() {
    assert_eq!(CalibrationService::normalize_nickname(" @example "), "example");
}
