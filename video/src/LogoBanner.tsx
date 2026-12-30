import React, { useEffect, useState } from "react";
import { AbsoluteFill, Img, continueRender, delayRender } from "remotion";
import logo from "../../assets/opensearch-logo.svg";
import onest from "../../crates/opensearch-browser/assets/fonts/Onest-SemiBold.ttf";

// The start page's tile colours, from crates/opensearch-browser/assets/ui/base.css.
const PAGE = "#e9e6f0";
const INK = "#17181c";
const YELLOW = "#ffd43b";
const CORAL = "#ff7a59";
const GREEN = "#a8e6c1";

export const LogoIcon: React.FC = () => <Img src={logo} width={512} height={512} />;

const Tile: React.FC<{ color: string; ink?: string; area: string; children: React.ReactNode }> = ({
  color,
  ink = INK,
  area,
  children,
}) => (
  <div
    style={{
      gridArea: area,
      backgroundColor: color,
      color: ink,
      borderRadius: 40,
      padding: 32,
      display: "flex",
      alignItems: "flex-end",
      fontSize: 27,
      lineHeight: 1.2,
      letterSpacing: "-0.01em",
    }}
  >
    {children}
  </div>
);

export const SocialBanner: React.FC = () => {
  const [font] = useState(() => delayRender("Loading Onest"));
  useEffect(() => {
    new FontFace("Onest", `url(${onest})`, { weight: "600" }).load().then((face) => {
      document.fonts.add(face);
      continueRender(font);
    });
  }, [font]);

  return (
    <AbsoluteFill
      style={{
        backgroundColor: PAGE,
        fontFamily: "Onest",
        fontWeight: 600,
        padding: 28,
        display: "grid",
        gap: 20,
        gridTemplateColumns: "480px 1fr 1fr 1fr",
        gridTemplateRows: "1fr 188px",
        gridTemplateAreas: '"mark name name name" "mark tor vault local"',
      }}
    >
      <div
        style={{
          gridArea: "mark",
          backgroundColor: CORAL,
          borderRadius: 40,
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <Img src={logo} width={500} height={500} />
      </div>
      <Tile color="#ffffff" area="name">
        <div>
          <div style={{ fontSize: 104, lineHeight: 1, letterSpacing: "-0.045em", marginLeft: -5 }}>OpenSearch</div>
          <div style={{ marginTop: 22, fontSize: 30, lineHeight: 1.3, color: "#5d5b68" }}>
            A private browser that searches your own library and the web.
          </div>
        </div>
      </Tile>
      <Tile color={YELLOW} area="tor">Tor in any tab</Tile>
      <Tile color={INK} ink="#ffffff" area="vault">Encrypted vault</Tile>
      <Tile color={GREEN} area="local">No telemetry</Tile>
    </AbsoluteFill>
  );
};
