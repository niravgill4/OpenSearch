import React from "react";
import { AbsoluteFill } from "remotion";
import { THEME } from "./theme";

export const LogoSvg: React.FC<{ size?: number }> = ({ size = 512 }) => (
  <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width={size} height={size} fill="none">
    <rect x="20" y="20" width="472" height="472" rx="112" fill="#090A0D" stroke="#222630" strokeWidth="4" />
    <path
      d="M 320.6 320.6 A 114 114 0 1 1 320.6 159.4"
      stroke="#F8FAFC"
      strokeWidth="34"
      strokeLinecap="butt"
    />
    <path
      d="M 338.7 183.0 A 114 114 0 0 1 338.7 297.0"
      stroke="#52525B"
      strokeWidth="34"
      strokeLinecap="butt"
    />
    <path
      d="M 312 312 L 392 392"
      stroke="#F8FAFC"
      strokeWidth="34"
      strokeLinecap="butt"
    />
    <path d="M 240 192 L 288 240 L 240 288 L 192 240 Z" fill="#F8FAFC" />
    <path d="M 240 218 L 262 240 L 240 262 L 218 240 Z" fill="#090A0D" />
  </svg>
);

export const LogoIcon: React.FC = () => (
  <AbsoluteFill style={{ backgroundColor: "transparent", alignItems: "center", justifyContent: "center" }}>
    <LogoSvg size={512} />
  </AbsoluteFill>
);

export const SocialBanner: React.FC = () => (
  <AbsoluteFill
    style={{
      backgroundColor: "#090A0D",
      display: "flex",
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
      padding: "0 80px",
      gap: 56,
      overflow: "hidden",
    }}
  >
    {/* Left Editorial Brand Anchor */}
    <div style={{ display: "flex", flexDirection: "column", gap: 22, maxWidth: 530 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 16 }}>
        <LogoSvg size={64} />
        <span
          style={{
            fontFamily: THEME.fontMono,
            fontSize: 13,
            letterSpacing: "0.14em",
            color: "#A1A1AA",
            border: "1px solid rgba(255, 255, 255, 0.12)",
            padding: "5px 12px",
            borderRadius: 6,
          }}
        >
          PUBLIC BETA · v0.1.0
        </span>
      </div>

      <div
        style={{
          fontFamily: THEME.fontSans,
          fontSize: 70,
          fontWeight: 800,
          letterSpacing: "-0.045em",
          lineHeight: 0.98,
          color: "#FAFAFA",
        }}
      >
        OpenSearch
      </div>

      <div
        style={{
          fontFamily: THEME.fontSans,
          fontSize: 24,
          color: "#A1A1AA",
          lineHeight: 1.44,
          fontWeight: 400,
        }}
      >
        Local encrypted search engine and Tor-isolated Rust browser. Zero telemetry.
      </div>
    </div>

    {/* Right Authentic Product Surface Crop */}
    <div
      style={{
        width: 500,
        height: 416,
        backgroundColor: "#111319",
        border: "1px solid rgba(255, 255, 255, 0.09)",
        borderRadius: 14,
        boxShadow: "0 2px 6px rgba(0,0,0,0.4), 0 24px 48px -12px rgba(0,0,0,0.75)",
        padding: 24,
        display: "flex",
        flexDirection: "column",
        gap: 18,
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
        <div style={{ display: "flex", gap: 7 }}>
          <div style={{ width: 10, height: 10, borderRadius: "50%", backgroundColor: "#27272A" }} />
          <div style={{ width: 10, height: 10, borderRadius: "50%", backgroundColor: "#27272A" }} />
          <div style={{ width: 10, height: 10, borderRadius: "50%", backgroundColor: "#27272A" }} />
        </div>
        <div
          style={{
            flex: 1,
            height: 34,
            borderRadius: 999,
            backgroundColor: "#090A0D",
            border: "1px solid rgba(255,255,255,0.08)",
            display: "flex",
            alignItems: "center",
            padding: "0 14px",
            gap: 10,
          }}
        >
          <div style={{ width: 7, height: 7, borderRadius: "50%", backgroundColor: "#34D399" }} />
          <span style={{ fontFamily: THEME.fontMono, fontSize: 13, color: "#E4E4E7" }}>
            opensearch://search?q=privacy
          </span>
        </div>
      </div>

      <div style={{ display: "flex", flexDirection: "column", gap: 14, marginTop: 4 }}>
        {[
          { host: "rust-lang.org", title: "Zero-Telemetry Search Architecture", time: "1.4 ms" },
          { host: "torproject.org", title: "Per-Tab Isolated Arti Circuits", time: "Tor Ready" },
          { host: "opensearch.vault", title: "OS-Cascade 64 KiB Encrypted Pages", time: "AES + XChaCha" },
        ].map((item, idx) => (
          <div
            key={item.host}
            style={{
              padding: "14px 16px",
              borderRadius: 10,
              backgroundColor: idx === 0 ? "#161922" : "transparent",
              border: idx === 0 ? "1px solid rgba(255,255,255,0.08)" : "1px solid rgba(255,255,255,0.04)",
              display: "flex",
              flexDirection: "column",
              gap: 5,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span style={{ fontFamily: THEME.fontMono, fontSize: 12, color: "#71717A" }}>{item.host}</span>
              <span style={{ fontFamily: THEME.fontMono, fontSize: 11, color: "#A1A1AA" }}>{item.time}</span>
            </div>
            <div style={{ fontFamily: THEME.fontSans, fontSize: 16, fontWeight: 600, color: "#F4F4F5" }}>
              {item.title}
            </div>
          </div>
        ))}
      </div>
    </div>
  </AbsoluteFill>
);
