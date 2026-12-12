#!/usr/bin/env node
/**
 * Zero-dependency Web Push (RFC 8291 aes128gcm + RFC 8292 VAPID ES256) worker
 * for Ára Alert using Node.js built-in `node:crypto`.
 *
 * Usage:
 *   node scripts/push_worker.mjs --keygen
 *   echo '{"subscription":...,"payload":...}' | VAPID_PUBLIC_KEY=... VAPID_PRIVATE_KEY=... node scripts/push_worker.mjs
 */
import crypto from "node:crypto";
import fs from "node:fs";

function b64u(buf) {
  return Buffer.from(buf).toString("base64url");
}

function unb64u(str) {
  return Buffer.from(str, "base64url");
}

if (process.argv.includes("--keygen")) {
  const { publicKey, privateKey } = crypto.generateKeyPairSync("ec", {
    namedCurve: "prime256v1",
  });
  const pubJwk = publicKey.export({ format: "jwk" });
  const privJwk = privateKey.export({ format: "jwk" });
  const rawPub = Buffer.concat([
    Buffer.from([0x04]),
    unb64u(pubJwk.x),
    unb64u(pubJwk.y),
  ]);
  console.log(
    JSON.stringify(
      {
        VAPID_PUBLIC_KEY: b64u(rawPub),
        VAPID_PRIVATE_KEY: privJwk.d,
      },
      null,
      2
    )
  );
  process.exit(0);
}

function buildVapidJwt(audience, subject, pubRawB64u, privD_B64u) {
  const pubRaw = unb64u(pubRawB64u);
  if (pubRaw.length !== 65 || pubRaw[0] !== 0x04) {
    throw new Error("Invalid VAPID_PUBLIC_KEY (expected 65-byte uncompressed P-256)");
  }
  const jwk = {
    kty: "EC",
    crv: "P-256",
    x: b64u(pubRaw.subarray(1, 33)),
    y: b64u(pubRaw.subarray(33, 65)),
    d: privD_B64u,
  };
  const keyObj = crypto.createPrivateKey({ key: jwk, format: "jwk" });
  const header = b64u(JSON.stringify({ typ: "JWT", alg: "ES256" }));
  const exp = Math.floor(Date.now() / 1000) + 12 * 3600;
  const payload = b64u(JSON.stringify({ aud: audience, exp, sub: subject }));
  const unsigned = `${header}.${payload}`;
  const sig = crypto.sign("sha256", Buffer.from(unsigned), {
    key: keyObj,
    dsaEncoding: "ieee-p1363",
  });
  return `${unsigned}.${b64u(sig)}`;
}

function hkdf(salt, ikm, info, length) {
  return Buffer.from(crypto.hkdfSync("sha256", ikm, salt, info, length));
}

function encryptAes128Gcm(userPubB64u, userAuthB64u, plaintextBuf) {
  const uaPub = unb64u(userPubB64u);
  const authSecret = unb64u(userAuthB64u);

  const ecdh = crypto.createECDH("prime256v1");
  ecdh.generateKeys();
  const asPub = ecdh.getPublicKey();
  const sharedSecret = ecdh.computeSecret(uaPub);

  const keyInfo = Buffer.concat([
    Buffer.from("WebPush: info\0"),
    uaPub,
    asPub,
  ]);
  const ikm = hkdf(authSecret, sharedSecret, keyInfo, 32);

  const salt = crypto.randomBytes(16);
  const cek = hkdf(salt, ikm, Buffer.from("Content-Encoding: aes128gcm\0"), 16);
  const nonce = hkdf(salt, ikm, Buffer.from("Content-Encoding: nonce\0"), 12);

  const padded = Buffer.concat([plaintextBuf, Buffer.from([0x02])]);
  const cipher = crypto.createCipheriv("aes-128-gcm", cek, nonce);
  const ciphertext = Buffer.concat([cipher.update(padded), cipher.final(), cipher.getAuthTag()]);

  const rs = Buffer.alloc(4);
  rs.writeUInt32BE(4096, 0);
  const idlen = Buffer.from([asPub.length]);
  return Buffer.concat([salt, rs, idlen, asPub, ciphertext]);
}

async function main() {
  const rawInput = fs.readFileSync(0, "utf8").trim();
  if (!rawInput) {
    console.error("No JSON input on stdin");
    process.exit(1);
  }
  const { subscription, payload } = JSON.parse(rawInput);
  const pubKey = process.env.VAPID_PUBLIC_KEY?.trim();
  const privKey = process.env.VAPID_PRIVATE_KEY?.trim();
  const subject = process.env.VAPID_SUBJECT?.trim() || "mailto:sanchez.martin093@gmail.com";

  if (!pubKey || !privKey) {
    console.error("Missing VAPID_PUBLIC_KEY or VAPID_PRIVATE_KEY");
    process.exit(2);
  }

  const endpointUrl = new URL(subscription.endpoint);
  const jwt = buildVapidJwt(endpointUrl.origin, subject, pubKey, privKey);
  const body = encryptAes128Gcm(
    subscription.keys.p256dh,
    subscription.keys.auth,
    Buffer.from(JSON.stringify(payload), "utf8")
  );

  const res = await fetch(subscription.endpoint, {
    method: "POST",
    headers: {
      "Content-Encoding": "aes128gcm",
      "Content-Type": "application/octet-stream",
      TTL: "900",
      Urgency: "high",
      Authorization: `vapid t=${jwt}, k=${pubKey}`,
    },
    body,
  });

  console.log(JSON.stringify({ status: res.status, ok: res.ok, gone: res.status === 404 || res.status === 410 }));
  process.exit(res.ok ? 0 : 3);
}

main().catch((err) => {
  console.error(err.message);
  process.exit(1);
});
