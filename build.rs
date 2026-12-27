//! Embeds the icon, version and manifest.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("winland.ico");
    std::fs::write(&ico, icon()).unwrap();
    let mut r = winresource::WindowsResource::new();
    r.set_icon(ico.to_str().unwrap());
    r.set("FileDescription", "Winland");
    r.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>"#,
    );
    r.compile().unwrap();
}

/// Draws the app icon: a black tile with a white pill and its drop.
fn icon() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 256];
    let mut dir = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut body: Vec<u8> = vec![];
    for n in sizes {
        let k = n as f32 / 32.0;
        let rr = |x: f32, y: f32, cx: f32, cy: f32, w: f32, h: f32, r: f32| {
            let (qx, qy) = ((x - cx).abs() - w / 2.0 + r, (y - cy).abs() - h / 2.0 + r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            (0.5 - d * k).clamp(0.0, 1.0)
        };
        let mut px = vec![];
        // Bitmaps in icons are stored bottom up.
        for j in (0..n).rev() {
            for i in 0..n {
                let (x, y) = ((i as f32 + 0.5) / k, (j as f32 + 0.5) / k);
                let tile = rr(x, y, 16.0, 16.0, 31.0, 31.0, 8.0);
                let ink = rr(x, y, 12.6, 16.0, 14.0, 9.0, 4.5).max(rr(x, y, 24.6, 16.0, 6.4, 6.4, 3.2));
                let v = (12.0 + (245.0 - 12.0) * ink) as u8;
                px.extend([v, v, v, (tile * 255.0) as u8]);
            }
        }
        let mask = vec![0u8; (n.div_ceil(32) * 4 * n) as usize];
        let len = 40 + px.len() + mask.len();
        dir.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        dir.extend((len as u32).to_le_bytes());
        dir.extend((6 + 16 * sizes.len() as u32 + body.len() as u32).to_le_bytes());
        for v in [40, n, n * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            body.extend(v.to_le_bytes());
        }
        body.extend(px);
        body.extend(mask);
    }
    dir.extend(body);
    dir
}
