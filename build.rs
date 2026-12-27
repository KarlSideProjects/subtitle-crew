fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rerun-if-changed=assets/logo.ico");
        println!("cargo:rerun-if-changed=assets/logo.rc");
        embed_resource::compile_for(
            "assets/logo.rc",
            ["subtitle-crew"],
            embed_resource::ParamsIncludeDirs(["assets"]),
        )
        .manifest_required()
        .unwrap();
    }
}
