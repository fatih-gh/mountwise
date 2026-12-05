use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let root = std::env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
        let version = std::env::var("CARGO_PKG_VERSION").unwrap();
        let comma = format!("{},0", version.replace('.', ","));
        let rc = std::fs::read_to_string("res/app.rc")
            .unwrap()
            .replace("{VERSION_COMMA}", &comma)
            .replace("{VERSION}", &version)
            .replace("{RES}", &format!("{root}/res"))
            .replace("{ROOT}", &root);
        let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("app.rc");
        std::fs::write(&out, rc).unwrap();
        embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
        let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
        slint_build::compile_with_config("ui/app.slint", config).unwrap();
    }
}
