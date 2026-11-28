fn main() {
    // 小窗網頁（遠端網址）只能呼叫這三個指令，權限在 capabilities/default.json
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["open_main", "hide_mini", "notify", "set_hit_regions", "set_strip_expanded"])),
    )
    .expect("tauri build 失敗");
}
