import React from "react";
import { AbsoluteFill, interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { GridBackdrop, ProgressFooter } from "../components/Shared";
import { THEME } from "../theme";

const PILLARS = [
  {
    num: "01",
    title: "OS-Cascade",
    desc: "BLAKE3 XOF + XChaCha20-Poly1305 + AES-256-GCM",
    color: THEME.cyan,
  },
  {
    num: "02",
    title: "2-Server XOR-PIR",
    desc: "Query shards without revealing target index",
    color: THEME.emerald,
  },
  {
    num: "03",
    title: "PQ Sphinx Mixnet",
    desc: "ML-KEM-1024 + X25519 + 8,192B constant cover stream",
    color: THEME.amber,
  },
  {
    num: "04",
    title: "Oblivious Split-State",
    desc: "k-of-k XOR shares with BLAKE3 integrity MAC",
    color: THEME.blue,
  },
];

export const IntroScene: React.FC = () => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const hero = spring({ frame, fps, config: { damping: 16, stiffness: 100 } });

  return (
    <AbsoluteFill>
      <GridBackdrop />
      <div
        style={{
          position: "relative",
          padding: "76px 72px",
          height: "100%",
          display: "flex",
          flexDirection: "column",
          justifyContent: "center",
        }}
      >
        <div
          style={{
            opacity: interpolate(hero, [0, 1], [0, 1]),
            transform: `translateY(${interpolate(hero, [0, 1], [30, 0])}px)`,
          }}
        >
          <div
            style={{
              fontFamily: THEME.fontMono,
              fontSize: 18,
              color: THEME.cyan,
              letterSpacing: "0.14em",
              textTransform: "uppercase",
              marginBottom: 16,
            }}
          >
            OpenSearch Privacy Architecture
          </div>
          <div
            style={{
              fontFamily: THEME.fontSans,
              fontSize: 72,
              fontWeight: 800,
              color: THEME.text,
              letterSpacing: "-0.03em",
              lineHeight: 1.05,
              maxWidth: 1300,
            }}
          >
            Beyond Single-Cipher Encryption
          </div>
          <div
            style={{
              fontFamily: THEME.fontSans,
              fontSize: 28,
              color: THEME.textMuted,
              marginTop: 18,
              maxWidth: 1120,
              lineHeight: 1.35,
            }}
          >
            How OpenSearch protects data at rest, hides search queries, defeats traffic-timing analysis, and splits session state.
          </div>
        </div>

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(4, 1fr)",
            gap: 24,
            marginTop: 56,
          }}
        >
          {PILLARS.map((p, idx) => {
            const cardSpring = spring({
              frame: Math.max(0, frame - 18 - idx * 8),
              fps,
              config: { damping: 16, stiffness: 110 },
            });
            return (
              <div
                key={p.num}
                style={{
                  backgroundColor: THEME.bgCard,
                  border: `1px solid ${p.color}55`,
                  borderTop: `4px solid ${p.color}`,
                  borderRadius: 18,
                  padding: "28px 24px",
                  opacity: interpolate(cardSpring, [0, 1], [0, 1]),
                  transform: `translateY(${interpolate(cardSpring, [0, 1], [36, 0])}px)`,
                }}
              >
                <div
                  style={{
                    fontFamily: THEME.fontMono,
                    fontSize: 16,
                    fontWeight: 700,
                    color: p.color,
                    marginBottom: 10,
                  }}
                >
                  METHOD {p.num}
                </div>
                <div
                  style={{
                    fontFamily: THEME.fontSans,
                    fontSize: 28,
                    fontWeight: 700,
                    color: THEME.text,
                    marginBottom: 10,
                  }}
                >
                  {p.title}
                </div>
                <div
                  style={{
                    fontFamily: THEME.fontMono,
                    fontSize: 16,
                    color: THEME.textMuted,
                    lineHeight: 1.45,
                  }}
                >
                  {p.desc}
                </div>
              </div>
            );
          })}
        </div>
      </div>
      <ProgressFooter step={1} total={5} label="Architecture Overview" />
    </AbsoluteFill>
  );
};
