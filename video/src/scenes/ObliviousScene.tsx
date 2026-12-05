import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { GridBackdrop, ProgressFooter, SceneHeader } from "../components/Shared";
import { THEME } from "../theme";

export const ObliviousScene: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const left = spring({ frame: Math.max(0, frame - 8), fps, config: { damping: 16 } });
  const right = spring({ frame: Math.max(0, frame - 42), fps, config: { damping: 16 } });

  return (
    <AbsoluteFill>
      <GridBackdrop />
      <div style={{ position: "relative", padding: "64px 72px", height: "100%" }}>
        <SceneHeader
          badge="Method 04 // Split Session State & Scope"
          badgeColor={THEME.blue}
          title="Oblivious Split-State + Honest Threat Model"
          subtitle="Session routing state is XOR-shared across k nodes with BLAKE3 MACs — and paired with embedded Tor for live web browsing."
        />

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "1.1fr 1fr",
            gap: 28,
            marginTop: 28,
          }}
        >
          {/* Left: Split-State XOR */}
          <div
            style={{
              backgroundColor: THEME.bgCard,
              border: `1px solid ${THEME.blue}66`,
              borderRadius: 18,
              padding: 28,
              opacity: interpolate(left, [0, 1], [0, 1]),
              transform: `translateY(${interpolate(left, [0, 1], [24, 0])}px)`,
            }}
          >
            <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.blue, fontWeight: 700 }}>
              k-OF-k OBLIVIOUS SESSION STATE (60 BYTES)
            </div>
            <div style={{ fontFamily: THEME.fontSans, fontSize: 26, fontWeight: 700, color: THEME.text, marginTop: 8 }}>
              State = Share_0 ⊕ Share_1 ⊕ Share_2
            </div>

            <div style={{ display: "flex", flexDirection: "column", gap: 14, marginTop: 22 }}>
              {[
                { label: "Share 0 (Node A)", hex: "7F A2 19 C4 ... + BLAKE3 MAC" },
                { label: "Share 1 (Node B)", hex: "31 08 E2 5B ... + BLAKE3 MAC" },
                { label: "Share 2 (Node C)", hex: "E5 11 4B 99 ... + BLAKE3 MAC" },
              ].map((s) => (
                <div
                  key={s.label}
                  style={{
                    padding: "14px 18px",
                    borderRadius: 12,
                    backgroundColor: THEME.bgCardAlt,
                    border: `1px solid ${THEME.border}`,
                    display: "flex",
                    justifyContent: "space-between",
                    fontFamily: THEME.fontMono,
                    fontSize: 16,
                  }}
                >
                  <span style={{ color: THEME.blue }}>{s.label}</span>
                  <span style={{ color: THEME.textMuted }}>{s.hex}</span>
                </div>
              ))}
            </div>

            <div style={{ fontFamily: THEME.fontSans, fontSize: 18, color: THEME.textMuted, marginTop: 20, lineHeight: 1.45 }}>
              Any 2 of 3 shares reveal zero bits of <code style={{ color: THEME.text }}>session_id</code> or <code style={{ color: THEME.text }}>destination_hash</code>.
            </div>
          </div>

          {/* Right: Real-world Scope Summary */}
          <div
            style={{
              backgroundColor: THEME.bgCard,
              border: `1px solid ${THEME.borderBright}`,
              borderRadius: 18,
              padding: 28,
              opacity: interpolate(right, [0, 1], [0, 1]),
              transform: `translateY(${interpolate(right, [0, 1], [24, 0])}px)`,
              display: "flex",
              flexDirection: "column",
              justifyContent: "space-between",
            }}
          >
            <div>
              <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.emerald, fontWeight: 700 }}>
                WHAT RUNS WHERE TODAY
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 16, marginTop: 20 }}>
                <div style={{ padding: 16, borderRadius: 12, backgroundColor: THEME.emeraldDim, border: `1px solid ${THEME.emerald}55` }}>
                  <div style={{ fontFamily: THEME.fontSans, fontSize: 20, fontWeight: 700, color: THEME.text }}>
                    Active Locally &amp; Cooperative Shards
                  </div>
                  <div style={{ fontFamily: THEME.fontSans, fontSize: 17, color: THEME.textMuted, marginTop: 6 }}>
                    OS-Cascade (.osvault), 2-Server XOR-PIR, PQ Sphinx Mixnet, and Oblivious Split-State.
                  </div>
                </div>

                <div style={{ padding: 16, borderRadius: 12, backgroundColor: THEME.amberDim, border: `1px solid ${THEME.amber}55` }}>
                  <div style={{ fontFamily: THEME.fontSans, fontSize: 20, fontWeight: 700, color: THEME.text }}>
                    Live Public Web Browsing
                  </div>
                  <div style={{ fontFamily: THEME.fontSans, fontSize: 17, color: THEME.textMuted, marginTop: 6 }}>
                    Embedded Tor (arti-client) + ShieldedSocksProxy (DoH + TrackerBlocker) + per-tab isolation.
                  </div>
                </div>
              </div>
            </div>

            <div style={{ fontFamily: THEME.fontMono, fontSize: 15, color: THEME.textDim }}>
              43/43 workspace tests passing // opensearch-browser --release
            </div>
          </div>
        </div>
      </div>
      <ProgressFooter step={5} total={5} label="Oblivious Split-State & Scope" />
    </AbsoluteFill>
  );
};
