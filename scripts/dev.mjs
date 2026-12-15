import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const args = process.argv.slice(process.argv[2] === "--" ? 3 : 2);
const options = { cwd: root, stdio: "inherit" };
const build = args[0] === "--package" ? args[1] : null;
if (build && build !== "native" && build !== process.platform) {
  console.error("Execute build:windows no Windows ou build:linux no Linux.");
  process.exit(1);
}

let child;
if (process.platform === "win32") {
  const local = join(root, "target", "windows-toolchain");
  const candidates = process.env.LENVIX_MSYS2_ROOT
    ? [process.env.LENVIX_MSYS2_ROOT]
    : [join(local, "msys64"), join(process.env.SystemDrive || "C:", "msys64")];
  const msys = candidates.find((path) =>
    ["usr/bin/bash.exe", "ucrt64/bin/cargo.exe", "ucrt64/bin/pkg-config.exe",
      "ucrt64/bin/libclang.dll", "ucrt64/lib/pkgconfig/gtk4.pc",
      "ucrt64/lib/pkgconfig/libgphoto2.pc"].every((file) => existsSync(join(path, file))),
  );
  if (!msys) {
    console.error("Lenvix: instale as dependências do MSYS2 UCRT64 listadas no README. Para uma instalação em outro local, defina LENVIX_MSYS2_ROOT.");
    process.exit(1);
  }

  const env = { ...process.env, MSYSTEM: "UCRT64", CHERE_INVOKING: "1" };
  if (msys === join(local, "msys64") && !env.CARGO_HOME && existsSync(join(local, "cargo-cache"))) {
    env.CARGO_HOME = join(local, "cargo-cache");
  }
  if (build && !existsSync(join(msys, "ucrt64/bin/makensis.exe"))) {
    console.error("No MSYS2 UCRT64, execute pacman -S --needed mingw-w64-ucrt-x86_64-nsis");
    process.exit(1);
  }
  child = spawn(join(msys, "usr", "bin", "bash.exe"), [
    "-lc",
    build ? 'exec bash packaging/windows/build-portable.sh --installer' :
    'export LIBCLANG_PATH="${LIBCLANG_PATH:-$(cygpath -am /ucrt64/bin)}"; bash packaging/windows/build-camera.sh "${CARGO_TARGET_DIR:-target}/camera" && exec /ucrt64/bin/cargo run --release -- "$@"',
    "lenvix",
    ...args,
  ], { ...options, env });
} else if (build && process.platform === "linux") {
  child = spawn("bash", ["-c", "cargo build --locked --release --bin lenvix && bash packaging/appimage/build-appimage.sh"], options);
} else if (build) {
  console.error("Plataforma sem pacote disponível.");
  process.exit(1);
} else {
  child = spawn("cargo", ["run", "--release", "--", ...args], options);
}

child.on("error", (error) => {
  console.error(error.message);
  process.exitCode = 1;
});
child.on("exit", (code, signal) => {
  process.exitCode = code ?? (signal === "SIGINT" ? 130 : 1);
});
