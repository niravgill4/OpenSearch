import React from "react";
import { Composition } from "remotion";
import { EncryptionExplainer } from "./EncryptionExplainer";

export const RemotionRoot: React.FC = () => {
  return (
    <Composition
      id="EncryptionExplainer"
      component={EncryptionExplainer}
      durationInFrames={840}
      fps={30}
      width={1920}
      height={1080}
    />
  );
};
