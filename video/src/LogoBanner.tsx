import React from "react";
import { AbsoluteFill } from "remotion";
import { THEME } from "./theme";

export const LogoSvg: React.FC<{ size?: number }> = ({ size = 512 }) => (
  <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width={size} height={size} fill="none">
    <defs>
      <linearGradient id="bgGrad" x1="0" y1="0" x2="512" y2="512" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#131722" />
        <stop offset="100%" stopColor="#0B0E14" />
      </linearGradient>
      <linearGradient id="ringGrad" x1="120" y1="96" x2="392" y2="392" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#38BDF8" />
        <stop offset="55%" stopColor="#0EA5E9" />
        <stop offset="100%" stopColor="#34D399" />
      </linearGradient>
      <linearGradient id="innerGlow" x1="160" y1="140" x2="320" y2="320" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#38BDF8" stopOpacity="0.20" />
        <stop offset="100%" stopColor="#34D399" stopOpacity="0.06" />
      </linearGradient>
    </defs>
    <rect x="24" y="24" width="464" height="464" rx="108" fill="url(#bgGrad)" stroke="#222838" strokeWidth="4" />
    <circle cx="232" cy="232" r="146" stroke="#1E293B" strokeWidth="6" strokeDasharray="16 12" />
    <circle cx="232" cy="232" r="106" fill="url(#innerGlow)" stroke="url(#ringGrad)" strokeWidth="26" />
    <path d="M312 312 L396 396" stroke="url(#ringGrad)" strokeWidth="32" strokeLinecap="round" />
    <path
      d="M232 174 L276 194 V234 C276 263 257 284 232 294 C207 284 188 263 188 234 V194 L232 174 Z"
      fill="#0B0E14"
      stroke="#F1F5F9"
      strokeWidth="10"
      strokeLinejoin="round"
    />
    <circle cx="232" cy="232" r="14" fill="#34D399" />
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
      backgroundColor: "#0B0E14",
      backgroundImage: `
        linear-gradient(to right, rgba(255, 255, 255, 0.03) 1px, transparent 1px),
        linear-gradient(to bottom, rgba(255, 255, 255, 0.03) 1px, transparent 1px)
      `,
      backgroundSize: "48px 48px",
      display: "flex",
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "center",
      padding: "0 72px",
      gap: 54,
    }}
  >
    <LogoSvg size={240} />
    <div style={{ display: "flex", flexDirection: "column", gap: 14, maxWidth: 800 }}>
      <div style={{ fontFamily: THEME.fontSans, fontSize: 78, fontWeight: 800, letterSpacing: "-0.04em", lineHeight: 1 }}>
        <span style={{ color: "#F8FAFC" }}>Open</span>
        <span style={{ color: "#38BDF8" }}>Search</span>
      </div>
      <div style={{ fontFamily: THEME.fontSans, fontSize: 28, color: "#CBD5E1", lineHeight: 1.35 }}>
        Local-first encrypted search engine, OS-Cascade vault, and Tor-isolated Rust browser.
      </div>
      <div style={{ display: "flex", gap: 12, marginTop: 10 }}>
        {["OS-Cascade", "Embedded Tor", "ML-KEM-1024", "XOR-PIR", "Ad & Popup Shield"].map((tag) => (
          <div
            key={tag}
            style={{
              padding: "8px 16px",
              borderRadius: 999,
              backgroundColor: "#131722",
              border: "1px solid #222838",
              fontFamily: THEME.fontMono,
              fontSize: 15,
              color: "#94A3B8",
            }}
          >
            {tag}
          </div>
        ))}
      </div>
    </div>
  </AbsoluteFill>
);
