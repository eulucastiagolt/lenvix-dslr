import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const args = process.argv.slice(process.argv[2] === "--" ? 3 : 2);
const options = { cwd: root, stdio: "inherit" };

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
  child = spawn(join(msys, "usr", "bin", "bash.exe"), [
    "-lc",
    'export LIBCLANG_PATH="${LIBCLANG_PATH:-$(cygpath -am /ucrt64/bin)}"; exec /ucrt64/bin/cargo run --release -- "$@"',
    "lenvix",
    ...args,
  ], { ...options, env });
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
