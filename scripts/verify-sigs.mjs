// Checks minisign signatures (the .sig files the Tauri bundler writes)
// against the update key the app trusts, so a release never offers an update
// every installed app would refuse.
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";

const lines = (base64) => Buffer.from(base64.trim(), "base64").toString("utf8").split(/\r?\n/);

/** The Ed25519 key and its id from tauri.conf.json's plugins.updater.pubkey. */
export function updateKey(pubkey) {
  const raw = Buffer.from(lines(pubkey)[1], "base64");
  if (raw.subarray(0, 2).toString() !== "Ed" || raw.length !== 42) throw new Error("The update key is not a minisign Ed25519 public key.");
  const x = raw.subarray(10).toString("base64url");
  return { id: raw.subarray(2, 10), key: createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" }) };
}

/** Throws unless `signature` (a .sig file's text) signs `file` with `trusted`'s key. */
export function checkSignature(file, signature, trusted) {
  const [, sigLine, trustedLine, globalLine] = lines(signature);
  const sig = Buffer.from(sigLine ?? "", "base64");
  if (sig.length !== 74) throw new Error(`${file}: the signature is not a minisign signature.`);
  if (!sig.subarray(2, 10).equals(trusted.id)) throw new Error(`${file}: signed with another key than the app's update key.`);
  const data = readFileSync(file);
  const algorithm = sig.subarray(0, 2).toString();
  const message = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
  if (!verify(null, message, trusted.key, sig.subarray(10))) throw new Error(`${file}: the signature does not match the file.`);
  const comment = (trustedLine ?? "").replace(/^trusted comment: /, "");
  const global = Buffer.from(globalLine ?? "", "base64");
  if (!verify(null, Buffer.concat([sig.subarray(10), Buffer.from(comment)]), trusted.key, global)) throw new Error(`${file}: the signature's trusted comment was changed.`);
  return comment;
}
