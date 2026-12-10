import React from 'react';
import {AbsoluteFill, Easing, interpolateColors, useCurrentFrame} from 'remotion';
import {AppearancePage, ClipPage, ControlsPage, HS, HomePage, MusicPage, TabStrip, TimerPage, al, tabC} from './app';
import {Island} from './island';
import {Cursor, DARK, REG_FONT, Theme, ThemeCtx, Words, clamp01, ease, lerp, useOpen} from './ui';

export const FPS = 30;
const OFF = 56;
export const TOTAL = 1330 + OFF;
const S = 1.25;
const W = 700;
const IO = Easing.bezier(0.65, 0, 0.35, 1);
const INK = '#161616';
const MS = '"Segoe UI","Segoe UI Variable Text",system-ui,sans-serif';

type Pg = 'home' | 'music' | 'timer' | 'clip' | 'ctrl' | 'set';
const SH: Record<Exclude<Pg, 'home'>, number> = {music: 298, timer: 316, clip: 487, ctrl: 420, set: 630};
const SEGS: {pg: Pg; from: number}[] = [
	{pg: 'home', from: 0}, {pg: 'music', from: 198}, {pg: 'timer', from: 328}, {pg: 'clip', from: 436},
	{pg: 'ctrl', from: 598}, {pg: 'home', from: 730}, {pg: 'set', from: 1000}, {pg: 'home', from: 1116},
];
const homeP3 = (f: number) => (f < 774 ? 0 : IO(clamp01((f - 774) / 26)));

/* ---------- world coords helpers ---------- */
type Ctx = {iw: number; ih: number; sw: number; sh: number};
type PosFn = (c: Ctx) => [number, number];
const N = (x: number, y: number): PosFn => (c) => [(x - c.iw / 2) * S, (y - c.ih / 2) * S];
const T = (i: number): PosFn => N(...tabC(i));
const WP: {t: number; p: PosFn}[] = [
	{t: 108, p: N(1150, 600)},
	{t: 192, p: T(1)}, {t: 200, p: T(1)},
	{t: 244, p: N(114, 256)}, {t: 306, p: N(114, 256)},
	{t: 322, p: T(2)}, {t: 332, p: T(2)},
	{t: 366, p: N(84, 256)}, {t: 384, p: N(84, 256)},
	{t: 428, p: T(4)}, {t: 440, p: T(4)},
	{t: 464, p: N(134, 148)}, {t: 474, p: N(134, 148)},
	{t: 486, p: N(273, 461)}, {t: 496, p: N(273, 461)},
	{t: 504, p: N(566, 148)}, {t: 512, p: N(566, 148)},
	{t: 526, p: N(273, 461)}, {t: 534, p: N(273, 461)},
	{t: 590, p: T(6)}, {t: 600, p: T(6)},
	{t: 614, p: N(221, 86)}, {t: 622, p: N(221, 86)}, {t: 646, p: N(356, 86)}, {t: 652, p: N(356, 86)},
	{t: 660, p: N(96, 258)}, {t: 668, p: N(96, 258)},
	{t: 680, p: N(265, 258)}, {t: 688, p: N(265, 258)},
	{t: 722, p: T(0)}, {t: 730, p: T(0)},
	{t: 768, p: N(661, 21)}, {t: 776, p: N(661, 21)},
	{t: 800, p: N(95, 21)}, {t: 808, p: N(95, 21)},
	{t: 850, p: N(552, 230)}, {t: 858, p: N(552, 230)},
	{t: 880, p: N(171, 426)}, {t: 884, p: N(171, 426)}, {t: 912, p: N(662, 426)}, {t: 916, p: N(662, 426)},
	{t: 922, p: N(350, 333)}, {t: 930, p: N(350, 333)}, {t: 938, p: N(323, 333)}, {t: 946, p: N(323, 333)},
	{t: 958, p: N(661, 21)}, {t: 968, p: N(661, 21)},
	{t: 990, p: T(7)}, {t: 1000, p: T(7)},
	{t: 1024, p: N(71, 362)}, {t: 1034, p: N(71, 362)},
	{t: 1056, p: N(577, 426)}, {t: 1066, p: N(577, 426)},
	{t: 1080, p: N(577, 330)}, {t: 1090, p: N(577, 330)},
	{t: 1108, p: T(0)}, {t: 1118, p: T(0)},
	{t: 1170, p: N(1150, 720)},
];
const PRESS = [196, 252, 300, 326, 372, 434, 470, 492, 508, 530, 596, 620, 664, 684, 726, 772, 804, 854, 884, 928, 944, 966, 996, 1030, 1062, 1086, 1114];
const HOLD: [number, number][] = [[620, 648], [884, 912]];

/* camera: only moves when it is showing something */
const CAM: number[][] = [
	[0, 0.95, 350, 200, 0, 0], [150, 1.0, 350, 190, 0, 0], [200, 1.0, 350, 190, 0, 0],
	[220, 1.4, 330, 150, 1, -2], [320, 1.4, 330, 150, 1, -2],
	[342, 1.5, 250, 140, 1, 2], [428, 1.5, 250, 140, 1, 2],
	[450, 1.1, 350, 240, 0, 0], [484, 1.1, 350, 240, 0, 0],
	[500, 1.35, 350, 320, 1, -2], [586, 1.35, 350, 320, 1, -2],
	[612, 1.25, 350, 215, 0, 1], [718, 1.25, 350, 215, 0, 1],
	[742, 1.1, 350, 215, 0, 0], [768, 1.1, 350, 215, 0, 0],
	[790, 1.2, 350, 230, 0, 0], [966, 1.2, 350, 230, 0, 0],
	[1004, 1.0, 350, 315, 0, 0], [1050, 1.0, 350, 315, 0, 0],
	[1058, 1.2, 480, 330, 1, -2], [1096, 1.2, 480, 330, 1, -2],
	[1120, 1.05, 350, 230, 0, 0], [1196, 1.0, 350, 230, 0, 0], [1330, 1.0, 350, 230, 0, 0],
];
const piece = (f: number, arr: number[][], i: number) => {
	if (f <= arr[0][0]) return arr[0][i];
	for (let k = 1; k < arr.length; k++) if (f <= arr[k][0]) return lerp(arr[k - 1][i], arr[k][i], IO(clamp01((f - arr[k - 1][0]) / (arr[k][0] - arr[k - 1][0]))));
	return arr[arr.length - 1][i];
};
const TABCUR: number[][] = [[0, 0], [196, 0], [206, 1], [326, 1], [336, 2], [434, 2], [444, 4], [596, 4], [606, 6], [726, 6], [736, 0], [996, 0], [1006, 7], [1114, 7], [1124, 0]];

/* ---------- decor ---------- */
const Bg: React.FC = () => {
	const f = useCurrentFrame();
	const a = Math.sin(f / 140) * 80, c = Math.cos(f / 170) * 80;
	return <AbsoluteFill style={{background: `radial-gradient(900px 700px at ${180 + a}px ${120 + c}px, rgba(169,155,255,.26), transparent), radial-gradient(1000px 800px at ${1750 - a}px ${960 - c}px, rgba(76,194,255,.28), transparent), radial-gradient(700px 600px at 1500px 80px, rgba(255,126,176,.10), transparent), linear-gradient(180deg,#f8f9fc,#eaeff8)`}} />;
};
const Footer: React.FC<{op: number}> = ({op}) => (
	<div style={{position: 'absolute', left: 0, right: 0, bottom: 34, textAlign: 'center', fontFamily: REG_FONT, fontSize: 20, color: 'rgba(0,0,0,.5)', opacity: op}}>
		Conceito não oficial · Sem afiliação com a Microsoft · Projeto de código aberto
	</div>
);
const TextCard: React.FC<{text: string; from: number; to: number; hold?: boolean}> = ({text, from, to, hold}) => {
	const f = useCurrentFrame();
	const out = hold ? 0 : ease(f, to - 14, 14);
	const op = ease(f, from, 8) * (1 - out);
	const sc = lerp(1.03, 1, ease(f, from, 40)) * lerp(1, 0.99, out);
	return (
		<AbsoluteFill style={{opacity: op, display: 'flex', alignItems: 'center', justifyContent: 'center', transform: `scale(${sc})`}}>
			<div style={{width: 1300}}><Words text={text} at={from + 6} gap={3} size={58} align="center" color={INK} font={MS} weight={400} /></div>
		</AbsoluteFill>
	);
};

/* ---------- themes ---------- */
const MID: Theme = {...DARK, island: '#030d06', text: '#8affa8', tile: '#0b2414', tileHi: '#12351f', accent: '#33ff77', onAccent: '#03140a', green: '#33ff77'};
const SAK_UNUSED: Theme = {...DARK, island: '#fbe3ec', text: '#3a1a28', tile: '#f1cfdb', tileHi: '#e8bfce', accent: '#e0517f', onAccent: '#ffffff', pink: '#c2417c', amber: '#a86400', green: '#1f8a55', light: true};
const THEME_KEYS = ['island', 'text', 'tile', 'tileHi', 'accent', 'onAccent', 'pink', 'amber', 'green'] as const;

const sizeAt = (f: number): [number, number] => {
	let h = 376;
	const hh = 376 + 84 * homeP3(f);
	for (let i = 1; i < SEGS.length; i++) {
		const m = IO(clamp01((f - (SEGS[i].from - 2)) / 16));
		const tg = SEGS[i].pg === 'home' ? hh : SH[SEGS[i].pg as Exclude<Pg, 'home'>];
		h = lerp(h, tg, m);
	}
	if (SEGS[0].pg === 'home' && f < SEGS[1].from - 2) h = hh;
	return [W, h];
};

export const NotchLaunch: React.FC = () => {
	const raw = useCurrentFrame();
	const f = raw - OFF;
	const [iw, ih] = sizeAt(f);
	const sw = iw * S, sh = ih * S;
	const ctx: Ctx = {iw, ih, sw, sh};

	const open = useOpen(118 + OFF);
	const sceneOp = ease(f, 100, 12) * (1 - ease(f, 1196, 12));
	const islOp = ease(f, 102, 10);

	// camera
	const z = piece(f, CAM, 1);
	const camX = (piece(f, CAM, 2) - iw / 2) * S, camY = (piece(f, CAM, 3) - ih / 2) * S;
	const rx = piece(f, CAM, 4), ry = piece(f, CAM, 5);

	// cursor
	let cp = WP[0].p(ctx);
	for (let i = 1; i < WP.length; i++) {
		if (f >= WP[i - 1].t && f <= WP[i].t) {
			const p = IO(clamp01((f - WP[i - 1].t) / Math.max(1, WP[i].t - WP[i - 1].t)));
			const a = WP[i - 1].p(ctx), b = WP[i].p(ctx);
			cp = [lerp(a[0], b[0], p), lerp(a[1], b[1], p)];
		}
	}
	if (f > WP[WP.length - 1].t) cp = WP[WP.length - 1].p(ctx);
	const held = HOLD.some(([a, b]) => f >= a && f < b);
	const press = held ? 1 : PRESS.reduce((m, tp) => { const d = f - tp; return d >= 0 && d < 8 ? Math.max(m, Math.sin((Math.PI * d) / 8)) : m; }, 0);
	const ripple = PRESS.reduce((r, tp) => { const d = f - tp; return d >= 0 && d < 16 ? d / 16 : r; }, -1);
	const curOp = ease(f, 106, 10) * (1 - ease(f, 1186, 10));

	// theme over time
	const th: Theme = {...DARK};
	const keys = [1030, 1044];
	for (const k of THEME_KEYS) th[k] = interpolateColors(f, keys, [DARK[k], MID[k]]);
	th.light = false;
	const geo = f >= 1090;
	if (geo) { th.font = 'Consolas,monospace'; th.lightFont = 'Consolas,monospace'; }
	const themeIdx = f < 1030 ? 0 : 6;
	const fontOpen = ease(f, 1062, 10) * (1 - ease(f, 1086, 8));

	// music / timer / clipboard / controls state
	const playing = f < 252 || f >= 300;
	const prog = 0.2 + (f - (f > 300 ? 48 : f > 252 ? f - 252 : 0)) / (30 * 216);
	const lyrT = f < 252 ? f - 206 : f < 300 ? 46 : 46 + (f - 300);
	const lyr = Math.min(3, Math.max(0, lyrT) / 38);
	const running = f >= 372;
	const secs = running ? 25 * 60 - Math.floor((f - 372) / 2) * 7 : 25 * 60;
	const sel = f < 470 ? -1 : f < 508 ? 0 : 2;
	const toast = Math.max(ease(f, 492, 8) * (1 - ease(f, 524, 8)), ease(f, 530, 8) * (1 - ease(f, 566, 10)));
	const vol = lerp(0.22, 0.74, IO(clamp01((f - 622) / 24)));

	// home / edit state
	const ed = ease(f, 774, 14) * (1 - ease(f, 966, 14));
	const p3 = homeP3(f);
	const pk = ease(f, 806, 22) * (1 - ease(f, 856, 22));
	const hs = (appear: number): HS => ({
		f, H: 376 + 84 * p3, p3, ed, appear, picker: pk, scroll: 344 * IO(clamp01((f - 814) / 28)),
		pal: ease(f, 928, 10) * (1 - ease(f, 946, 10)), tint: f >= 944 ? 2 : 0,
		bShow: ease(f, 862, 16), bCol: 0, bW: 1 + 3 * IO(clamp01((f - 886) / 26)),
		drag: 0, rsz: f >= 884 && f < 914 ? 0.5 : 0, playing, prog, lyr,
		hoverK: f >= 846 && f < 858 ? 8 : -1, pressK: f >= 854 && f < 859 ? 8 : -1,
	});

	const pageEl = (pg: Pg, from: number, idx: number) => {
		const d = from + OFF;
		if (pg === 'home') return <HomePage s={hs(idx === 0 ? 124 : from + 6)} />;
		if (pg === 'music') return <MusicPage d={d} lyr={lyr} playing={playing} prog={prog} />;
		if (pg === 'timer') return <TimerPage d={d} secs={secs} running={running} />;
		if (pg === 'clip') return <ClipPage d={d} sel={sel} toast={toast} />;
		if (pg === 'ctrl') return <ControlsPage d={d} vol={vol} dark={f < 664} keep={f >= 684} f={f} />;
		return <AppearancePage d={d} theme={themeIdx} fontOpen={fontOpen} fontName={geo ? 'Consolas' : 'Segoe UI'} />;
	};

	const tabCur = piece(f, TABCUR, 1);

	return (
		<AbsoluteFill style={{background: '#eef2fa'}}>
			<Bg />
			<TextCard text="Uma nova ilha dinâmica para o Windows 11." from={8} to={150} />
			<AbsoluteFill style={{opacity: sceneOp}}>
				<AbsoluteFill style={{perspective: 2200, overflow: 'hidden'}}>
					<div style={{position: 'absolute', left: 960, top: 540, width: 0, height: 0, transformStyle: 'preserve-3d', transform: `scale(${z}) rotateX(${rx}deg) rotateY(${ry}deg) translate3d(${-camX}px, ${-camY}px, 0)`}}>
						<div style={{opacity: islOp}}>
							<ThemeCtx.Provider value={th}>
								<Island dock="float" pillTop x={-sw / 2} y={-sh / 2} w={iw} h={ih} scale={S} open={open} pillW={210}>
									<div style={{position: 'absolute', inset: 0, fontFamily: th.font ?? REG_FONT}}>
										<TabStrip cur={tabCur} />
										{SEGS.map((s, i) => {
											const nxt = SEGS[i + 1];
											const op = (i === 0 ? 1 : ease(f, s.from + 2, 8)) * (nxt ? 1 - ease(f, nxt.from, 8) : 1);
											if (op <= 0.001) return null;
											return <div key={i} style={{position: 'absolute', inset: 0, opacity: op}}>{pageEl(s.pg, s.from, i)}</div>;
										})}
									</div>
								</Island>
							</ThemeCtx.Provider>
						</div>
						<div style={{position: 'absolute', left: cp[0], top: cp[1], transform: `scale(${1.15 / z})`, transformOrigin: '0 0', opacity: curOp, zIndex: 50}}>
							{ripple >= 0 && <div style={{position: 'absolute', left: 4 - 40 * ripple - 6, top: 2 - 40 * ripple - 6, width: 12 + 80 * ripple, height: 12 + 80 * ripple, borderRadius: 100, border: '3px solid rgba(0,120,212,.6)', opacity: 1 - ripple}} />}
							<Cursor x={0} y={0} press={press} />
						</div>
					</div>
				</AbsoluteFill>
			</AbsoluteFill>
			<TextCard text="Uma nova ilha dinâmica. Código aberto." from={1208 + OFF} to={1330 + OFF} hold />
			<Footer op={Math.max(1 - ease(f, 90, 14), ease(f, 1198, 20))} />
		</AbsoluteFill>
	);
};
void al;
