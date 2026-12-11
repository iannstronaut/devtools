fn main() {
    println!("cargo:rerun-if-changed=ic_app.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("ic_app.ico");
        res.set("ProductName", "Devtools");
        res.set(
            "FileDescription",
            "Devtools — Local Development Server Manager (PostgreSQL, Elasticsearch, Kibana)",
        );
        res.set("CompanyName", "Devtools");
        res.set("OriginalFilename", "devtools.exe");
        res.set("InternalName", "devtools");
        if let Err(e) = res.compile() {
            panic!("Failed to compile Windows icon/version resources: {}", e);
        }
    }
}
