// Signature format adapted from Discord Quest Helper, Copyright (c) 2025 Masterain (MIT).
import { createHash, createPublicKey, verify } from "node:crypto";
import { createReadStream, readFileSync } from "node:fs";
import { basename } from "node:path";

const [version, installer] = process.argv.slice(2);
if (!/^\d+\.\d+\.\d+$/.test(version ?? "") || !installer) {
  throw new Error(
    "Pass the stable release version and the signed NSIS installer",
  );
}

function decodedLines(value) {
  return Buffer.from(value.trim(), "base64")
    .toString("utf8")
    .trim()
    .split(/\r?\n/);
}

const [, publicLine] = decodedLines(
  process.env.DESKTOP_ALCHEMY_UPDATE_PUBLIC_KEY ?? "",
);
const publicRecord = Buffer.from(publicLine ?? "", "base64");
if (
  publicRecord.length !== 42 ||
  publicRecord.toString("ascii", 0, 2) !== "Ed"
) {
  throw new Error("Invalid Desktop Alchemy update public key");
}
const publicKey = createPublicKey({
  key: {
    kty: "OKP",
    crv: "Ed25519",
    x: publicRecord.subarray(10).toString("base64url"),
  },
  format: "jwk",
});
const [, signatureLine, commentLine, globalLine] = decodedLines(
  readFileSync(`${installer}.sig`, "utf8"),
);
const signature = Buffer.from(signatureLine ?? "", "base64");
const globalSignature = Buffer.from(globalLine ?? "", "base64");
const comment = commentLine?.replace(/^trusted comment: /, "");
const [timestamp, file, release, extra] = comment?.split("\t") ?? [];
if (
  signature.length !== 74 ||
  signature.toString("ascii", 0, 2) !== "ED" ||
  !signature.subarray(2, 10).equals(publicRecord.subarray(2, 10)) ||
  globalSignature.length !== 64 ||
  !/^timestamp:\d+$/.test(timestamp ?? "") ||
  file !== `file:${basename(installer)}` ||
  release !== `version:${version}` ||
  extra !== undefined
) {
  throw new Error(
    "Update signature metadata does not match the public key, installer, and version",
  );
}
const hash = createHash("blake2b512");
for await (const chunk of createReadStream(installer)) hash.update(chunk);
const detached = signature.subarray(10);
if (
  !verify(null, hash.digest(), publicKey, detached) ||
  !verify(
    null,
    Buffer.concat([detached, Buffer.from(comment)]),
    publicKey,
    globalSignature,
  )
) {
  throw new Error(
    "Update signature did not authenticate the installer and the version",
  );
}
console.log(`Verified ${basename(installer)} for ${version}`);
