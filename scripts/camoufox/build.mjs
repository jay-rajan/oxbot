// Build-time only. Fetches pinned input, removes unused fonts, and stages the
// complete runtime. Never called by the installed app or browser startup.
import { createWriteStream } from "node:fs";
import { randomUUID } from "node:crypto";
import {
  chmod,
  cp,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  rename,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawn } from "node:child_process";
import { pipeline } from "node:stream/promises";
import { Readable } from "node:stream";
import { sha256, verifyBundle } from "./assets.mjs";

const here = dirname(fileURLToPath(import.meta.url));
// The pin: which Camoufox release, per system and chip, and where its parts
// sit in the archive. oxbot's own is browser-pin.json; a build for another
// system passes its own (--pin).
async function readPin(file = resolve(here, "browser-pin.json")) {
  return JSON.parse(await readFile(file, "utf8"));
}
export const pin = await readPin();

async function run(program, args, cwd) {
  await new Promise((done, fail) => {
    const child = spawn(program, args, {
      stdio: ["ignore", "ignore", "inherit"],
      ...(cwd ? { cwd } : {}),
    });
    child.on("error", fail);
    child.on("exit", (code) =>
      code === 0 ? done() : fail(new Error(`${program} failed (${code})`)),
    );
  });
}

export async function verifiedArchive(
  file,
  variant,
  { download = true, version = pin.version } = {},
) {
  try {
    if ((await sha256(file)) === variant.sha256) return file;
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  if (!download)
    throw new Error("Camoufox archive checksum does not match the pin");
  await mkdir(dirname(file), { recursive: true });
  const part = `${file}.part-${process.pid}`;
  try {
    const url = `https://github.com/daijro/camoufox/releases/download/v${version}/${variant.asset}`;
    const response = await fetch(url);
    if (!response.ok || !response.body)
      throw new Error(`Camoufox download failed (${response.status})`);
    await pipeline(
      Readable.fromWeb(response.body),
      createWriteStream(part, { flags: "wx", mode: 0o600 }),
    );
    if ((await sha256(part)) !== variant.sha256)
      throw new Error("Downloaded Camoufox failed checksum verification");
    await rename(part, file);
  } finally {
    await rm(part, { force: true });
  }
  return file;
}

export async function treeBytes(root) {
  let bytes = 0;
  for (const item of await readdir(root, { withFileTypes: true })) {
    const file = resolve(root, item.name);
    if (item.isDirectory()) bytes += await treeBytes(file);
    else if (item.isFile()) bytes += (await stat(file)).size;
  }
  return bytes;
}

export async function build({
  arch = process.arch,
  output = resolve(here, "../../target/camoufox-bundle"),
  archive,
  pinFile,
} = {}) {
  const pin = await readPin(pinFile);
  const platform = process.platform;
  const target = pin.platforms[platform];
  if (!target || !target.variants[arch])
    throw new Error(`The pin has no Camoufox for ${platform} ${arch}`);
  if (arch !== process.arch)
    throw new Error(
      "Build on the target architecture; native npm dependencies cannot be cross-copied",
    );
  const variant = target.variants[arch];
  // Refuse to replace an arbitrary caller-supplied directory. Only an output
  // from this builder can be upgraded in place.
  try {
    await stat(output);
    const existing = JSON.parse(
      await readFile(resolve(output, "bundle.json"), "utf8"),
    );
    if (existing.schema !== 1 || existing.source !== pin.source)
      throw new Error("Output is not a generated Camoufox bundle");
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    try {
      await stat(output);
      throw new Error("Refusing to replace an unrelated output directory");
    } catch (missing) {
      if (missing.code !== "ENOENT") throw missing;
    }
  }
  const file =
    archive ?? resolve(here, "../../target/tools-cache", variant.asset);
  await verifiedArchive(file, variant, {
    download: !archive,
    version: pin.version,
  });
  await mkdir(dirname(output), { recursive: true });
  const stage = await mkdtemp(resolve(dirname(output), ".camoufox-stage-"));
  try {
    await mkdir(resolve(stage, "browser"));
    if (platform === "darwin")
      await run("/usr/bin/ditto", ["-x", "-k", file, resolve(stage, "browser")]);
    else await run("unzip", ["-q", file, "-d", resolve(stage, "browser")]);
    // Camoufox's own fonts (for passing as another system): the computer's
    // fonts are used instead.
    await rm(resolve(stage, "browser", target.omit), {
      recursive: true,
      force: true,
    });
    for (const name of [
      "runtime.mjs",
      "adapter.mjs",
      "service.mjs",
      "mcp.mjs",
      "tool-specs.mjs",
      "files.mjs",
      "session-cookies.mjs",
      "snapshot.mjs",
      "element-facts.js",
      "window-bridge.mjs",
      "assets.mjs",
      "package.json",
      "package-lock.json",
      "browser-pin.json",
      "README.md",
      "window-addon",
    ])
      await cp(resolve(here, name), resolve(stage, name), { recursive: true });
    // Install only the locked production graph in the staging directory.
    // Copying checkout node_modules can include extraneous packages or leave
    // symlinks pointing back into the developer's machine.
    // Run inside the staging folder: npm 11's `ci --prefix` refuses a lock
    // file that's in sync ("Missing: .camoufox-stage-… from lock file").
    await run(
      "npm",
      ["ci", "--omit=dev", "--ignore-scripts", "--no-audit", "--no-fund"],
      stage,
    );
    const executable = resolve(stage, target.executable);
    const manifest = {
      schema: 1,
      platform,
      arch,
      version: pin.version,
      source: pin.source,
      sourceArchiveSha256: variant.sha256,
      executable: target.executable,
      executableSha256: await sha256(executable),
      fontsPath: target.fonts,
      addonsPath: target.addons,
      fonts: "native-system",
      configuration: "native",
      releaseReady: false,
    };
    await writeFile(
      resolve(stage, "bundle.json"),
      JSON.stringify(manifest, null, 2) + "\n",
    );
    await verifyBundle(stage, { platform, arch });
    const sizes = {
      browser: await treeBytes(resolve(stage, "browser")),
      dependencies: await treeBytes(resolve(stage, "node_modules")),
      total: await treeBytes(stage),
    };
    await writeFile(
      resolve(stage, "sizes.json"),
      JSON.stringify(sizes, null, 2) + "\n",
    );
    // The staging folder is private (mkdtemp); the bundle is read by
    // whoever runs oxbot, which may be a user of its own.
    await chmod(stage, 0o755);
    // Replace only generated output. A staging failure leaves a previous build intact.
    const old = resolve(dirname(output), `.camoufox-previous-${randomUUID()}`);
    try {
      await rename(output, old);
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
    }
    try {
      await rename(stage, output);
    } catch (error) {
      try {
        await rename(old, output);
      } catch {}
      throw error;
    }
    await rm(old, { recursive: true, force: true });
    console.log(JSON.stringify({ output, ...sizes }));
    return { output, sizes };
  } finally {
    await rm(stage, { recursive: true, force: true });
  }
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  const args = process.argv.slice(2),
    options = {};
  for (let i = 0; i < args.length; i += 2) {
    const key = {
      "--arch": "arch",
      "--out": "output",
      "--archive": "archive",
      "--pin": "pinFile",
    }[args[i]];
    if (!key || !args[i + 1])
      throw new Error(
        "Usage: node build.mjs [--arch arm64|x64] [--out DIR] [--archive PINNED_ZIP] [--pin PIN_JSON]",
      );
    options[key] = key === "arch" ? args[i + 1] : resolve(args[i + 1]);
  }
  await build(options);
}
