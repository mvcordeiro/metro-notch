import React from 'react';
import {Composition} from 'remotion';
import {FPS, NotchLaunch, TOTAL} from './Video';
export const Root: React.FC = () => (
	<Composition id="NotchLaunch" component={NotchLaunch} durationInFrames={TOTAL} fps={FPS} width={1920} height={1080} />
);
