use super::check_explicit_config;

#[test]
fn only_an_explicit_missing_config_is_an_error() {
    let dir = std::env::temp_dir().join(format!("congminal-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("临时目录");
    let missing = dir.join("missing.toml");
    let existing = dir.join("present.toml");
    std::fs::write(&existing, "").expect("写临时文件");
    // 默认路径不存在是正常的，不能报错。
    assert!(check_explicit_config(false, Some(&missing)).is_ok());
    // 显式指定又不存在：报错并带上路径，方便发现拼错。
    let message = check_explicit_config(true, Some(&missing)).expect_err("应当报错");
    assert!(message.contains("配置文件不存在"), "{message}");
    assert!(message.contains("missing.toml"), "{message}");
    // 显式指定且存在：放行。
    assert!(check_explicit_config(true, Some(&existing)).is_ok());
    assert!(check_explicit_config(true, None).is_ok());
    std::fs::remove_dir_all(&dir).ok();
}
