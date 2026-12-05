import React from "react";
import { AbsoluteFill, Sequence } from "remotion";
import { IntroScene } from "./scenes/IntroScene";
import { CascadeScene } from "./scenes/CascadeScene";
import { PirScene } from "./scenes/PirScene";
import { MixnetScene } from "./scenes/MixnetScene";
import { ObliviousScene } from "./scenes/ObliviousScene";

export const EncryptionExplainer: React.FC = () => {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={120}>
        <IntroScene />
      </Sequence>
      <Sequence from={120} durationInFrames={180}>
        <CascadeScene />
      </Sequence>
      <Sequence from={300} durationInFrames={180}>
        <PirScene />
      </Sequence>
      <Sequence from={480} durationInFrames={180}>
        <MixnetScene />
      </Sequence>
      <Sequence from={660} durationInFrames={180}>
        <ObliviousScene />
      </Sequence>
    </AbsoluteFill>
  );
};
