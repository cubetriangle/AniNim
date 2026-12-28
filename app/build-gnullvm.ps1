# Builds AniNim without Visual Studio, with the linker that ships in Rust itself.
# Needs rustup. Any argument goes to cargo, for example: .\build-gnullvm.ps1 test --release
$ErrorActionPreference = "Stop"
$llvm = "stable-x86_64-pc-windows-gnullvm"
$gnu = "stable-x86_64-pc-windows-gnu"
# The gnu toolchain only supplies import libraries (gdi32, opengl32...) missing from gnullvm.
$have = (rustup toolchain list) -join "`n"
foreach ($t in $llvm, $gnu) {
    if ($have -notmatch [regex]::Escape($t) + "(\s|$)") {
        rustup toolchain install $t --profile minimal --force-non-host
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
    }
}
$libs = foreach ($t in $llvm, $gnu) {
    $triple = $t -replace "^stable-", ""
    "-Lnative=" + (Join-Path (rustc "+$t" --print sysroot) "lib\rustlib\$triple\lib\self-contained")
}
# Separated by 0x1f, so that folders may have spaces in their names.
$flags = @("-Clinker-flavor=ld.lld", "-Clink-self-contained=yes") + $libs + "-Lnative=$PSScriptRoot\link-libs"
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER = "rust-lld"
$cargo = if ($args.Count) { $args } else { @("build", "--release") }
Push-Location $PSScriptRoot
try { cargo "+$llvm" @cargo } finally { Pop-Location }
exit $LASTEXITCODE
