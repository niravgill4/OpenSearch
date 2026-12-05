import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { GridBackdrop, ProgressFooter, SceneHeader } from "../components/Shared";
import { THEME } from "../theme";

const STAGES = [
  {
    title: "Plaintext 64 KiB Page",
    sub: "65,468 B payload",
    detail: "Index, history, or AI vector page in LockedKey RAM",
    color: THEME.textMuted,
    nonce: "VirtualLock + Zeroize",
  },
  {
    title: "Layer 1: BLAKE3 Whitening",
    sub: "Keyed XOF stream XOR",
    detail: "H(k1, page_id || xnonce) ⊕ plaintext",
    color: THEME.cyan,
    nonce: "0B extra overhead",
  },
  {
    title: "Layer 2: XChaCha20-Poly1305",
    sub: "192-bit random XNonce",
    detail: "ARX stream cipher + 16B Poly1305 AEAD tag",
    color: THEME.emerald,
    nonce: "24B nonce + 16B tag",
  },
  {
    title: "Layer 3: AES-256-GCM",
    sub: "96-bit random Nonce",
    detail: "Independent block cipher + 16B GHASH tag",
    color: THEME.amber,
    nonce: "12B nonce + 16B tag",
  },
  {
    title: ".osvault Page + Merkle Root",
    sub: "65,536 B aligned on disk",
    detail: "Tampering 1 bit breaks AEAD + BLAKE3 Merkle tree",
    color: THEME.blue,
    nonce: "Argon2id + DPAPI key",
  },
];

export const CascadeScene: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  // Animated packet moving across the 5 stages
  const packetProgress = interpolate(frame, [25, 145], [0, 4], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <AbsoluteFill>
      <GridBackdrop />
      <div style={{ position: "relative", padding: "64px 72px", height: "100%" }}>
        <SceneHeader
          badge="Method 01 // Data at Rest"
          badgeColor={THEME.cyan}
          title="OS-Cascade: 3-Layer Vault Encryption"
          subtitle="Even if one cipher is broken in the future, two independent cryptographic layers still protect every 64 KiB page."
        />

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(5, 1fr)",
            gap: 20,
            marginTop: 52,
            position: "relative",
          }}
        >
          {STAGES.map((stage, i) => {
            const appear = spring({
              frame: Math.max(0, frame - i * 10),
              fps,
              config: { damping: 16, stiffness: 120 },
            });
            const active = Math.abs(packetProgress - i) < 0.65;
            const passed = packetProgress >= i;

            return (
              <div
                key={stage.title}
                style={{
                  backgroundColor: active ? "#17253B" : THEME.bgCard,
                  border: `2px solid ${active ? stage.color : passed ? `${stage.color}88` : THEME.border}`,
                  borderRadius: 18,
                  padding: "26px 20px",
                  minHeight: 360,
                  display: "flex",
                  flexDirection: "column",
                  justifyContent: "space-between",
                  opacity: interpolate(appear, [0, 1], [0, 1]),
                  transform: `translateY(${interpolate(appear, [0, 1], [30, 0])}px) scale(${active ? 1.03 : 1})`,
                }}
              >
                <div>
                  <div
                    style={{
                      fontFamily: THEME.fontMono,
                      fontSize: 15,
                      fontWeight: 700,
                      color: stage.color,
                      marginBottom: 10,
                    }}
                  >
                    {i === 0 ? "INPUT" : i === 4 ? "OUTPUT" : `CIPHER ${i}`}
                  </div>
                  <div
                    style={{
                      fontFamily: THEME.fontSans,
                      fontSize: 24,
                      fontWeight: 700,
                      color: THEME.text,
                      lineHeight: 1.2,
                      marginBottom: 10,
                    }}
                  >
                    {stage.title}
                  </div>
                  <div
                    style={{
                      fontFamily: THEME.fontMono,
                      fontSize: 15,
                      color: stage.color,
                      marginBottom: 16,
                    }}
                  >
                    {stage.sub}
                  </div>
                  <div
                    style={{
                      fontFamily: THEME.fontSans,
                      fontSize: 18,
                      color: THEME.textMuted,
                      lineHeight: 1.4,
                    }}
                  >
                    {stage.detail}
                  </div>
                </div>

                <div
                  style={{
                    marginTop: 20,
                    padding: "10px 12px",
                    borderRadius: 10,
                    backgroundColor: THEME.bgCardAlt,
                    border: `1px solid ${THEME.border}`,
                    fontFamily: THEME.fontMono,
                    fontSize: 14,
                    color: THEME.text,
                  }}
                >
                  {stage.nonce}
                </div>
              </div>
            );
          })}
        </div>

        {/* Moving data-byte bar */}
        <div
          style={{
            marginTop: 48,
            backgroundColor: THEME.bgCard,
            border: `1px solid ${THEME.border}`,
            borderRadius: 14,
            padding: "18px 28px",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          <div style={{ fontFamily: THEME.fontMono, fontSize: 18, color: THEME.textMuted }}>
            PAGE_SIZE = <span style={{ color: THEME.text }}>65,536 B</span> &nbsp;|&nbsp;
            PAYLOAD = <span style={{ color: THEME.cyan }}>65,468 B</span> &nbsp;|&nbsp;
            CASCADE OVERHEAD = <span style={{ color: THEME.amber }}>68 B</span>
          </div>
          <div style={{ fontFamily: THEME.fontMono, fontSize: 18, color: THEME.emerald }}>
            3 Independent Subkeys via BLAKE3 KDF
          </div>
        </div>
      </div>
      <ProgressFooter step={2} total={5} label="OS-Cascade Vault Encryption" />
    </AbsoluteFill>
  );
};
