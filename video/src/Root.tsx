import React from "react";
import { Composition } from "remotion";
import { EncryptionExplainer } from "./EncryptionExplainer";
import { LogoIcon, SocialBanner } from "./LogoBanner";

export const RemotionRoot: React.FC = () => {
  return (
    <>
      <Composition
        id="EncryptionExplainer"
        component={EncryptionExplainer}
        durationInFrames={840}
        fps={30}
        width={1920}
        height={1080}
      />
      <Composition
        id="LogoIcon"
        component={LogoIcon}
        durationInFrames={1}
        fps={30}
        width={512}
        height={512}
      />
      <Composition
        id="SocialBanner"
        component={SocialBanner}
        durationInFrames={1}
        fps={30}
        width={1280}
        height={640}
      />
    </>
  );
};
