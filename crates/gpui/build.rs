fn main() -> std::io::Result<()> {
    println!("cargo::rerun-if-changed=lune.rc");
    println!("cargo::rerun-if-changed=../../packaging/windows/lune.ico");
    embed_resource::compile("lune.rc", embed_resource::NONE)
        .manifest_required()
        .map_err(std::io::Error::other)
}
