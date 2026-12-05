import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { GridBackdrop, ProgressFooter, SceneHeader } from "../components/Shared";
import { THEME } from "../theme";

const HOPS = [
  { name: "Hop 1 (Entry)", kem: "ML-KEM-1024 + X25519", color: THEME.cyan },
  { name: "Hop 2 (Middle)", kem: "ML-KEM-1024 + X25519", color: THEME.amber },
  { name: "Hop 3 (Exit)", kem: "ML-KEM-1024 + X25519", color: THEME.emerald },
];

export const MixnetScene: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const activeHop = interpolate(frame, [15, 115], [0, 2.4], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  // 8 constant-rate slots moving across the bottom stream
  const streamOffset = interpolate(frame, [0, 180], [0, 240]);

  return (
    <AbsoluteFill>
      <GridBackdrop />
      <div style={{ position: "relative", padding: "64px 72px", height: "100%" }}>
        <SceneHeader
          badge="Method 03 // Post-Quantum Routing"
          badgeColor={THEME.amber}
          title="PQ Sphinx Mixnet + Constant Cover Traffic"
          subtitle="Every packet is 8,192 bytes, layered with ML-KEM-1024 + X25519 + XChaCha20-Poly1305, and padded with dummy frames."
        />

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(3, 1fr)",
            gap: 28,
            marginTop: 28,
          }}
        >
          {HOPS.map((hop, idx) => {
            const appear = spring({
              frame: Math.max(0, frame - idx * 10),
              fps,
              config: { damping: 16 },
            });
            const isActive = Math.abs(activeHop - idx) < 0.6;
            return (
              <div
                key={hop.name}
                style={{
                  backgroundColor: isActive ? "#17253B" : THEME.bgCard,
                  border: `2px solid ${isActive ? hop.color : THEME.border}`,
                  borderRadius: 18,
                  padding: 28,
                  opacity: interpolate(appear, [0, 1], [0, 1]),
                  transform: `translateY(${interpolate(appear, [0, 1], [24, 0])}px)`,
                }}
              >
                <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: hop.color, fontWeight: 700 }}>
                  {hop.name}
                </div>
                <div style={{ fontFamily: THEME.fontSans, fontSize: 26, fontWeight: 700, color: THEME.text, marginTop: 8 }}>
                  Peels 1 Sphinx Layer
                </div>
                <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.textMuted, marginTop: 14, lineHeight: 1.6 }}>
                  <div>• Decapsulate {hop.kem}</div>
                  <div>• Decrypt XChaCha20-Poly1305</div>
                  <div>• Re-pad tail to <span style={{ color: THEME.text }}>8,192 B</span></div>
                </div>
              </div>
            );
          })}
        </div>

        {/* Constant-Rate Cover Traffic Stream */}
        <div
          style={{
            marginTop: 42,
            backgroundColor: THEME.bgCard,
            border: `1px solid ${THEME.borderBright}`,
            borderRadius: 18,
            padding: "24px 28px",
          }}
        >
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 18,
            }}
          >
            <div style={{ fontFamily: THEME.fontMono, fontSize: 17, color: THEME.amber, fontWeight: 700 }}>
              COVER TRAFFIC SCHEDULER (FIXED CADENCE: 1 FRAME / INTERVAL)
            </div>
            <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.textMuted }}>
              Wire Observer Sees: Uniform 8,192 B Ciphertext Stream 24/7
            </div>
          </div>

          <div style={{ display: "flex", gap: 16, overflow: "hidden" }}>
            {Array.from({ length: 8 }).map((_, idx) => {
              const isReal = idx === 1 || idx === 4 || idx === 6;
              return (
                <div
                  key={idx}
                  style={{
                    flex: "0 0 198px",
                    padding: "16px 14px",
                    borderRadius: 12,
                    backgroundColor: isReal ? THEME.emeraldDim : THEME.bgCardAlt,
                    border: `1px solid ${isReal ? THEME.emerald : THEME.borderBright}`,
                    transform: `translateX(${-streamOffset * 0.35}px)`,
                  }}
                >
                  <div
                    style={{
                      fontFamily: THEME.fontMono,
                      fontSize: 15,
                      fontWeight: 700,
                      color: isReal ? THEME.emerald : THEME.textMuted,
                    }}
                  >
                    {isReal ? "REAL FRAME" : "COVER FRAME"}
                  </div>
                  <div style={{ fontFamily: THEME.fontMono, fontSize: 14, color: THEME.textDim, marginTop: 6 }}>
                    8,192 B // PQ-AEAD
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
      <ProgressFooter step={4} total={5} label="PQ Sphinx Mixnet + Cover Traffic" />
    </AbsoluteFill>
  );
};
