import React from "react";
import { interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { THEME } from "../theme";

export const SceneHeader: React.FC<{
  badge: string;
  badgeColor: string;
  title: string;
  subtitle: string;
}> = ({ badge, badgeColor, title, subtitle }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const enter = spring({ frame, fps, config: { damping: 18, stiffness: 120 } });
  const y = interpolate(enter, [0, 1], [24, 0]);
  const opacity = interpolate(enter, [0, 1], [0, 1]);

  return (
    <div
      style={{
        opacity,
        transform: `translateY(${y}px)`,
        marginBottom: 36,
      }}
    >
      <div
        style={{
          display: "inline-flex",
          alignItems: "center",
          gap: 8,
          padding: "6px 14px",
          borderRadius: 999,
          backgroundColor: `${badgeColor}20`,
          border: `1px solid ${badgeColor}66`,
          color: badgeColor,
          fontFamily: THEME.fontMono,
          fontSize: 16,
          fontWeight: 700,
          letterSpacing: "0.06em",
          textTransform: "uppercase",
          marginBottom: 14,
        }}
      >
        <span
          style={{
            width: 8,
            height: 8,
            borderRadius: "50%",
            backgroundColor: badgeColor,
          }}
        />
        {badge}
      </div>
      <div
        style={{
          fontFamily: THEME.fontSans,
          fontSize: 52,
          fontWeight: 800,
          color: THEME.text,
          letterSpacing: "-0.02em",
          lineHeight: 1.12,
        }}
      >
        {title}
      </div>
      <div
        style={{
          fontFamily: THEME.fontSans,
          fontSize: 24,
          color: THEME.textMuted,
          marginTop: 10,
          maxWidth: 1300,
          lineHeight: 1.35,
        }}
      >
        {subtitle}
      </div>
    </div>
  );
};

export const GridBackdrop: React.FC = () => (
  <div
    style={{
      position: "absolute",
      inset: 0,
      backgroundColor: THEME.bg,
      backgroundImage: `
        linear-gradient(to right, rgba(30, 41, 59, 0.32) 1px, transparent 1px),
        linear-gradient(to bottom, rgba(30, 41, 59, 0.32) 1px, transparent 1px)
      `,
      backgroundSize: "64px 64px",
    }}
  />
);

export const ProgressFooter: React.FC<{
  step: number;
  total: number;
  label: string;
}> = ({ step, total, label }) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const pct = interpolate(frame, [0, durationInFrames], [0, 100], {
    extrapolateRight: "clamp",
  });

  return (
    <div
      style={{
        position: "absolute",
        left: 72,
        right: 72,
        bottom: 40,
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 24,
      }}
    >
      <div
        style={{
          fontFamily: THEME.fontMono,
          fontSize: 16,
          color: THEME.textDim,
        }}
      >
        OPENSEARCH CRYPTOGRAPHY // {step}/{total} — {label}
      </div>
      <div
        style={{
          width: 320,
          height: 6,
          borderRadius: 999,
          backgroundColor: THEME.border,
          overflow: "hidden",
        }}
      >
        <div
          style={{
            width: `${pct}%`,
            height: "100%",
            backgroundColor: THEME.cyan,
            borderRadius: 999,
          }}
        />
      </div>
    </div>
  );
};
