// An issuer and a website that share no code with OpenSearch, for the test in ../age.rs. They
// speak over standard input and output, one JSON message a line.
import 'reflect-metadata';
import { createInterface } from 'node:readline';
import { webcrypto as crypto } from 'node:crypto';
import * as x509 from '@peculiar/x509';
import { CoseKey, DeviceKey, DeviceResponse, Issuer, SessionTranscript, SignatureAlgorithm, Verifier } from '@owf/mdoc';

const AGE = 'eu.europa.ec.av.1';
const ES256 = { name: 'ECDSA', namedCurve: 'P-256', hash: 'SHA-256' };
x509.cryptoProvider.set(crypto);
const imported = (jwk, use) => crypto.subtle.importKey('jwk', { ...jwk, key_ops: [use] }, ES256, true, [use]);
const context = {
  crypto: {
    random: (n) => crypto.getRandomValues(new Uint8Array(n)),
    digest: async ({ bytes }) => new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)),
  },
  cose: {
    sign1: {
      sign: async ({ toBeSigned, key }) => new Uint8Array(await crypto.subtle.sign(ES256, await imported(key.jwk, 'sign'), toBeSigned)),
      verify: async ({ toBeVerified, signature, key }) => crypto.subtle.verify(ES256, await imported(key.jwk, 'verify'), signature, toBeVerified),
    },
  },
  x509: {
    getSubjectNameField: ({ certificate, field }) => new x509.X509Certificate(certificate).subjectName.getField(field),
    getPublicKey: async ({ certificate }) =>
      CoseKey.fromJwk(await crypto.subtle.exportKey('jwk', await new x509.X509Certificate(certificate).publicKey.export(ES256, ['verify']))),
    verifyCertificateChain: ({ x5chain }) => ({ chain: x5chain }),
    getCertificateData: ({ certificate }) => {
      const c = new x509.X509Certificate(certificate);
      return { issuerName: c.issuer, subjectName: c.subject, serialNumber: c.serialNumber, thumbprint: '', notBefore: c.notBefore, notAfter: c.notAfter, pem: c.toString('pem') };
    },
  },
};
const day = 86_400_000;
const time = (days) => new Date(Math.floor((Date.now() + days * day) / 1000) * 1000);
const keys = await crypto.subtle.generateKey(ES256, true, ['sign', 'verify']);
const certificate = new Uint8Array((await x509.X509CertificateGenerator.createSelfSigned({
  name: 'CN=Age issuer, C=PT', keys, signingAlgorithm: ES256, notBefore: time(-2), notAfter: time(90),
})).rawData);
const signingKey = CoseKey.fromJwk(await crypto.subtle.exportKey('jwk', keys.privateKey));
const decoded = (part) => JSON.parse(Buffer.from(part, 'base64url'));

async function issue({ body, nonce, issuer }) {
  const credentials = [];
  for (const jwt of body.proofs.jwt) {
    const [header, payload, signature] = jwt.split('.');
    const { typ, alg, jwk } = decoded(header);
    const claims = decoded(payload);
    const signed = await crypto.subtle.verify(ES256, await imported(jwk, 'verify'), Buffer.from(signature, 'base64url'), Buffer.from(`${header}.${payload}`));
    if (!signed || typ !== 'openid4vci-proof+jwt' || alg !== 'ES256' || claims.nonce !== nonce || claims.aud !== issuer) throw new Error('bad proof of key');
    const document = await new Issuer(AGE, context)
      .addIssuerNamespace(AGE, { age_over_18: true, age_over_21: true })
      .sign({
        signingKey, algorithm: SignatureAlgorithm.ES256, digestAlgorithm: 'SHA-256', certificates: [certificate],
        validityInfo: { signed: time(-1), validFrom: time(-1), validUntil: time(30) },
        deviceKeyInfo: { deviceKey: DeviceKey.fromJwk(jwk) },
      });
    credentials.push({ credential: document.encodedForOid4Vci });
  }
  return { credentials };
}

async function check({ token, clientId, nonce, responseUri }) {
  const sessionTranscript = await SessionTranscript.forOid4Vp({ clientId, nonce, responseUri }, context);
  const deviceResponse = DeviceResponse.decode(Buffer.from(token, 'base64url'));
  await Verifier.verifyDeviceResponse({ deviceResponse, sessionTranscript, trustedCertificates: [{ issuance: [certificate] }] }, context);
  const [document] = deviceResponse.documents;
  const shown = [...document.issuerSigned.issuerNamespaces.issuerNamespaces.get(AGE)].map((i) => [i.elementIdentifier, i.elementValue]);
  return { shown };
}

for await (const line of createInterface({ input: process.stdin })) {
  const { do: what, ...rest } = JSON.parse(line);
  const reply = await (what === 'issue' ? issue(rest) : check(rest)).catch((e) => ({ error: String(e.stack ?? e) }));
  console.log(JSON.stringify(reply));
}
