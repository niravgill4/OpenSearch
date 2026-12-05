import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { GridBackdrop, ProgressFooter, SceneHeader } from "../components/Shared";
import { THEME } from "../theme";

export const PirScene: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();

  const step1 = spring({ frame: Math.max(0, frame - 10), fps, config: { damping: 16 } });
  const step2 = spring({ frame: Math.max(0, frame - 55), fps, config: { damping: 16 } });
  const step3 = spring({ frame: Math.max(0, frame - 105), fps, config: { damping: 16 } });

  return (
    <AbsoluteFill>
      <GridBackdrop />
      <div style={{ position: "relative", padding: "64px 72px", height: "100%" }}>
        <SceneHeader
          badge="Method 02 // Private Queries"
          badgeColor={THEME.emerald}
          title="2-Server Information-Theoretic XOR-PIR"
          subtitle="Fetch record #2 from a database across two non-colluding shards without either shard learning which index you asked for."
        />

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "1fr 1.2fr 1fr",
            gap: 28,
            marginTop: 28,
            alignItems: "stretch",
          }}
        >
          {/* Client Query Split */}
          <div
            style={{
              backgroundColor: THEME.bgCard,
              border: `1px solid ${THEME.emerald}66`,
              borderRadius: 18,
              padding: 28,
              opacity: interpolate(step1, [0, 1], [0, 1]),
              transform: `translateY(${interpolate(step1, [0, 1], [24, 0])}px)`,
            }}
          >
            <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.emerald, fontWeight: 700 }}>
              1. CLIENT BITMASK SPLIT
            </div>
            <div style={{ fontFamily: THEME.fontSans, fontSize: 26, fontWeight: 700, color: THEME.text, marginTop: 8 }}>
              Target Index = 2
            </div>
            <div style={{ fontFamily: THEME.fontMono, fontSize: 18, color: THEME.textMuted, marginTop: 22, lineHeight: 1.9 }}>
              <div>e_target = <span style={{ color: THEME.emerald }}>[0, 0, 1, 0, 0]</span></div>
              <div>mask_A   = <span style={{ color: THEME.cyan }}>[1, 0, 1, 1, 0]</span> (random)</div>
              <div>mask_B   = <span style={{ color: THEME.amber }}>[1, 0, 0, 1, 0]</span> (A ⊕ e)</div>
            </div>
            <div
              style={{
                marginTop: 24,
                padding: 14,
                borderRadius: 12,
                backgroundColor: THEME.emeraldDim,
                fontFamily: THEME.fontSans,
                fontSize: 17,
                color: THEME.text,
              }}
            >
              Each mask alone looks 100% uniform random — zero bits leaked!
            </div>
          </div>

          {/* Two Non-Colluding Shards */}
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 22,
              opacity: interpolate(step2, [0, 1], [0, 1]),
              transform: `translateY(${interpolate(step2, [0, 1], [24, 0])}px)`,
            }}
          >
            <div
              style={{
                flex: 1,
                backgroundColor: THEME.bgCard,
                border: `1px solid ${THEME.cyan}66`,
                borderRadius: 18,
                padding: 24,
              }}
            >
              <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.cyan, fontWeight: 700 }}>
                SHARD SERVER A (Replica)
              </div>
              <div style={{ fontFamily: THEME.fontSans, fontSize: 22, fontWeight: 700, color: THEME.text, marginTop: 6 }}>
                Receives mask_A = [1, 0, 1, 1, 0]
              </div>
              <div style={{ fontFamily: THEME.fontMono, fontSize: 17, color: THEME.textMuted, marginTop: 12 }}>
                resp_A = R[0] ⊕ <span style={{ color: THEME.emerald }}>R[2]</span> ⊕ R[3]
              </div>
            </div>

            <div
              style={{
                flex: 1,
                backgroundColor: THEME.bgCard,
                border: `1px solid ${THEME.amber}66`,
                borderRadius: 18,
                padding: 24,
              }}
            >
              <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.amber, fontWeight: 700 }}>
                SHARD SERVER B (Replica)
              </div>
              <div style={{ fontFamily: THEME.fontSans, fontSize: 22, fontWeight: 700, color: THEME.text, marginTop: 6 }}>
                Receives mask_B = [1, 0, 0, 1, 0]
              </div>
              <div style={{ fontFamily: THEME.fontMono, fontSize: 17, color: THEME.textMuted, marginTop: 12 }}>
                resp_B = R[0] ⊕ R[3]
              </div>
            </div>
          </div>

          {/* Client Reconstruction */}
          <div
            style={{
              backgroundColor: THEME.bgCard,
              border: `2px solid ${THEME.emerald}`,
              borderRadius: 18,
              padding: 28,
              opacity: interpolate(step3, [0, 1], [0, 1]),
              transform: `translateY(${interpolate(step3, [0, 1], [24, 0])}px)`,
              display: "flex",
              flexDirection: "column",
              justifyContent: "space-between",
            }}
          >
            <div>
              <div style={{ fontFamily: THEME.fontMono, fontSize: 16, color: THEME.emerald, fontWeight: 700 }}>
                3. XOR RECONSTRUCTION
              </div>
              <div style={{ fontFamily: THEME.fontSans, fontSize: 26, fontWeight: 700, color: THEME.text, marginTop: 8 }}>
                resp_A ⊕ resp_B
              </div>
              <div style={{ fontFamily: THEME.fontMono, fontSize: 18, color: THEME.textMuted, marginTop: 22, lineHeight: 1.8 }}>
                <div>(R[0] ⊕ R[2] ⊕ R[3])</div>
                <div>⊕ (R[0] ⊕ R[3])</div>
                <div style={{ color: THEME.emerald, fontWeight: 700, marginTop: 8 }}>
                  = R[2] (Exact Record!)
                </div>
              </div>
            </div>

            <div
              style={{
                padding: 14,
                borderRadius: 12,
                backgroundColor: THEME.bgCardAlt,
                border: `1px solid ${THEME.border}`,
                fontFamily: THEME.fontMono,
                fontSize: 15,
                color: THEME.textMuted,
              }}
            >
              R[0] and R[3] cancel out: X ⊕ X = 0
            </div>
          </div>
        </div>
      </div>
      <ProgressFooter step={3} total={5} label="2-Server XOR-PIR" />
    </AbsoluteFill>
  );
};
