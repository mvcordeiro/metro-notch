import React from 'react';
import {Img, interpolate, staticFile, useCurrentFrame} from 'remotion';
import {ACCENTS, Enter, Icon, LIGHT_FONT, REG_FONT, Tabs, Tile, clamp01, lerp, useSpr, useT} from './ui';

export type Dock = 'top' | 'bottom' | 'left' | 'right' | 'float';

export const Island: React.FC<{
	dock: Dock; x: number; y: number; w: number; h: number; scale?: number; open: number;
	pill?: React.ReactNode; pillW?: number; pillTop?: boolean; children?: React.ReactNode;
}> = ({dock, x, y, w, h, scale = 1, open, pill, pillW, pillTop, children}) => {
	const t = useT();
	const W = w * scale, H = h * scale;
	const side = dock === 'left' || dock === 'right';
	const pw = side ? 34 : pillW ?? 200, ph = side ? 140 : 38;
	let px = x + W / 2 - pw / 2, py = y + H / 2 - ph / 2;
	if (dock === 'top' || pillTop) py = y;
	if (dock === 'bottom') py = y + H - ph;
	if (dock === 'left') px = x;
	if (dock === 'right') px = x + W - pw;
	const o = open;
	const r = lerp(19, 34, clamp01(o));
	const rr = `${r}px`;
	const radius = {
		top: `0 0 ${rr} ${rr}`, bottom: `${rr} ${rr} 0 0`, left: `0 ${rr} ${rr} 0`, right: `${rr} 0 0 ${rr}`, float: rr,
	}[dock];
	const contentOp = clamp01((o - 0.35) / 0.4);
	return (
		<div style={{
			position: 'absolute', left: lerp(px, x, o), top: lerp(py, y, o), width: lerp(pw, W, o), height: lerp(ph, H, o),
			background: t.island, borderRadius: radius, overflow: 'hidden',
			boxShadow: `0 ${30 * clamp01(o) + 6}px ${80 * clamp01(o) + 20}px rgba(0,20,60,0.32), 0 0 0 1px rgba(255,255,255,${t.light ? 0.5 : 0.07})`,
		}}>
			<div style={{position: 'absolute', inset: 0, display: 'flex', alignItems: 'center', justifyContent: 'center', opacity: 1 - clamp01(o * 3), gap: 10}}>
				{pill ?? <div style={{width: 9, height: 9, borderRadius: 9, background: t.accent, boxShadow: `0 0 12px ${t.accent}`}} />}
			</div>
			<div style={{width: w, height: h, transform: `scale(${scale})`, transformOrigin: '0 0', opacity: contentOp, fontFamily: REG_FONT, color: t.text}}>
				{children}
			</div>
		</div>
	);
};

const Pad: React.FC<{children: React.ReactNode; style?: React.CSSProperties}> = ({children, style}) => (
	<div style={{position: 'absolute', left: 24, right: 24, top: 56, bottom: 24, ...style}}>{children}</div>
);

/* ---------- HOME ---------- */
export const HomePage: React.FC<{d?: number}> = ({d = 0}) => {
	const t = useT();
	return (
		<>
			<Tabs active="Home" />
			<Pad style={{display: 'grid', gridTemplateColumns: '1.95fr 1fr 1fr', gridTemplateRows: '1fr 1fr', gap: 10}}>
				<Enter at={d} style={{gridRow: '1 / 3'}}>
					<div style={{height: '100%', background: t.accent, borderRadius: 8, color: t.onAccent, padding: '22px 26px', position: 'relative', boxSizing: 'border-box'}}>
						<div style={{fontSize: 19, fontFamily: LIGHT_FONT}}>Bom dia</div>
						<div style={{fontFamily: LIGHT_FONT, fontSize: 124, lineHeight: 1, marginTop: 30, letterSpacing: -4}}>8:54</div>
						<div style={{position: 'absolute', left: 26, bottom: 22, fontSize: 19, fontFamily: LIGHT_FONT}}>Quinta, 10 de dez.</div>
						<div style={{position: 'absolute', right: 20, bottom: 18, background: 'rgba(0,0,0,.14)', padding: '9px 16px', borderRadius: 6, fontSize: 14, fontWeight: 600}}>Personalizar</div>
					</div>
				</Enter>
				<Enter at={d + 4}>
					<Tile bg={t.light ? '#ead9bd' : '#2a2113'} style={{height: '100%', padding: '18px 20px', boxSizing: 'border-box'}}>
						<div style={{color: t.amber, fontSize: 15, fontWeight: 600}}>São Paulo</div>
						<div style={{fontFamily: LIGHT_FONT, fontSize: 54, marginTop: 14}}>24°</div>
						<div style={{color: t.dim, fontSize: 14, marginTop: 4}}>Ensolarado</div>
					</Tile>
				</Enter>
				<Enter at={d + 8}>
					<Tile style={{height: '100%', padding: '18px 20px', boxSizing: 'border-box'}}>
						<div style={{color: t.dim, fontSize: 15, fontWeight: 600}}>A seguir</div>
						<div style={{fontFamily: LIGHT_FONT, fontSize: 24, marginTop: 16}}>Reunião de design</div>
						<div style={{color: t.accent === '#4cc2ff' ? t.accent : t.accent, fontSize: 15, marginTop: 6}}>em 36 min</div>
					</Tile>
				</Enter>
				<Enter at={d + 12} style={{gridColumn: '2 / 4'}}>
					<Tile bg={t.light ? '#ecd0da' : '#2a1018'} style={{height: '100%', padding: '18px 20px', boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'space-between'}}>
						<div style={{display: 'flex', alignItems: 'center', gap: 16}}>
							<Img src={staticFile('cover.jpg')} style={{width: 64, height: 64, borderRadius: 6, objectFit: 'cover', flex: 'none', display: 'block'}} />
							<div style={{flex: 1}}>
								<div style={{fontFamily: LIGHT_FONT, fontSize: 21}}>Everybody Wants to Rule the World</div>
								<div style={{color: t.dim, fontSize: 14}}>Tears for Fears</div>
							</div>
							<Icon n="prev" size={18} color={t.dim} />
							<div style={{width: 44, height: 44, borderRadius: 44, background: t.pink, display: 'grid', placeItems: 'center'}}><Icon n="pause" size={20} color="#1a0610" /></div>
							<Icon n="next" size={18} color={t.dim} />
						</div>
						<div style={{height: 4, borderRadius: 4, background: 'rgba(255,255,255,.15)'}}><div style={{width: '38%', height: '100%', borderRadius: 4, background: t.pink}} /></div>
					</Tile>
				</Enter>
			</Pad>
		</>
	);
};

/* ---------- MUSIC ---------- */
const LYRICS = [
	'Letras sincronizadas',
	'linha por linha,',
	'no ritmo da música',
	'sem tirar os olhos',
	'do que você faz',
];
export const MusicPage: React.FC<{d?: number; line: number; playing?: boolean; prog?: number}> = ({d = 0, line: lineF, playing = true, prog = 0.33}) => {
	const t = useT();
	const line = Math.round(lineF);
	const el = Math.floor(prog * 216), rem = 216 - el;
	const mmss = (x: number) => `${Math.floor(x / 60)}:${String(x % 60).padStart(2, '0')}`;
	return (
		<>
			<Tabs active="Music" />
			<Pad>
				<Enter at={d} style={{position: 'absolute', left: 0, top: 0}}>
					<Img src={staticFile('cover.jpg')} style={{width: 192, height: 192, borderRadius: 6, objectFit: 'cover', flex: 'none', display: 'block'}} />
					<div style={{display: 'flex', justifyContent: 'center', alignItems: 'center', gap: 22, marginTop: 14}}>
						<Icon n="prev" size={18} color={t.dim} />
						<div style={{width: 46, height: 46, borderRadius: 46, background: t.accent, display: 'grid', placeItems: 'center'}}><Icon n={playing ? 'pause' : 'play'} size={20} color={t.onAccent} /></div>
						<Icon n="next" size={18} color={t.dim} />
					</div>
				</Enter>
				<div style={{position: 'absolute', left: 224, right: 0, top: 0}}>
					<Enter at={d + 4}>
						<div style={{display: 'flex', justifyContent: 'space-between'}}>
							<div>
								<div style={{fontFamily: LIGHT_FONT, fontSize: 30, whiteSpace: 'nowrap'}}>Everybody Wants to Rule the World</div>
								<div style={{color: t.dim, fontSize: 15}}>Tears for Fears</div>
							</div>
						</div>
					</Enter>
					<div style={{marginTop: 26, height: 150, overflow: 'hidden', position: 'relative'}}>
						<div style={{transform: `translateY(${-lineF * 38 + 38}px)`, transition: 'none'}}>
							{LYRICS.map((l, i) => {
								const dist = Math.abs(i - line);
								const on = i === line;
								return (
									<div key={i} style={{height: 38, fontFamily: LIGHT_FONT, fontSize: on ? 28 : 22, color: on ? t.text : t.faint, opacity: on ? 1 : Math.max(0.25, 0.7 - dist * 0.2), lineHeight: '38px', whiteSpace: 'nowrap'}}>{l}</div>
								);
							})}
						</div>
					</div>
				</div>
				<div style={{position: 'absolute', left: 224, right: 0, bottom: 0}}>
					<div style={{height: 5, borderRadius: 5, background: 'rgba(255,255,255,.16)', position: 'relative'}}>
						<div style={{width: `${prog * 100}%`, height: '100%', borderRadius: 5, background: t.accent}} />
					</div>
					<div style={{display: 'flex', justifyContent: 'space-between', color: t.dim, fontSize: 13, marginTop: 8}}><span>{mmss(el)}</span><span>-{mmss(rem)}</span></div>
				</div>
			</Pad>
		</>
	);
};

/* ---------- TIMER ---------- */
export const TimerPage: React.FC<{d?: number; secs: number; running: boolean}> = ({d = 0, secs, running}) => {
	const t = useT();
	const mm = String(Math.floor(secs / 60)).padStart(2, '0'), ss = String(secs % 60).padStart(2, '0');
	return (
		<>
			<Tabs active="Timer" />
			<Pad>
				<Enter at={d} style={{position: 'absolute', left: 0, top: 0, width: '48%'}}>
					<div style={{display: 'flex', background: t.tile, borderRadius: 8, padding: 3, width: '100%', boxSizing: 'border-box', fontSize: 14, fontWeight: 600}}>
						{['25 / 5', '30 / 5', 'Personalizado'].map((s, i) => (
							<div key={s} style={{flex: 1, height: 34, display: 'grid', placeItems: 'center', borderRadius: 6, background: i === 0 ? t.accent : 'transparent', color: i === 0 ? t.onAccent : t.text}}>{s}</div>
						))}
					</div>
				</Enter>
				<Enter at={d + 5} style={{position: 'absolute', left: 0, top: 64}}>
					<div style={{fontFamily: LIGHT_FONT, fontSize: 118, lineHeight: 1, letterSpacing: -3, fontVariantNumeric: 'tabular-nums'}}>{mm}:{ss}</div>
					<div style={{color: t.dim, fontSize: 15, marginTop: 6}}>{running ? 'Foco' : 'Pronto'}</div>
					<div style={{display: 'flex', gap: 10, marginTop: 14}}>
						<div style={{width: 138, height: 44, borderRadius: 6, background: t.accent, color: t.onAccent, display: 'grid', placeItems: 'center', fontWeight: 600, fontSize: 15}}>{running ? 'Pausar' : 'Iniciar'}</div>
						<div style={{width: 46, height: 44, borderRadius: 6, background: t.tile, display: 'grid', placeItems: 'center'}}><Icon n="reset" size={19} /></div>
					</div>
				</Enter>
				<div style={{position: 'absolute', left: '64%', top: 0, bottom: 0, width: 1, background: 'rgba(255,255,255,.12)'}} />
				<Enter at={d + 10} style={{position: 'absolute', left: '67.5%', top: 4}}>
					<div style={{color: t.dim, fontSize: 15}}>Hora local</div>
					<div style={{fontFamily: LIGHT_FONT, fontSize: 52, marginTop: 8}}>8:54</div>
				</Enter>
			</Pad>
		</>
	);
};

/* ---------- CLIPBOARD ---------- */
export const ClipPage: React.FC<{d?: number; sel: number}> = ({d = 0, sel}) => {
	const t = useT();
	const items = [
		{c: 'Ligar pra Ana às 18h', w: 1}, {c: 'Lançar o Notch na sexta', w: 1},
		{c: '#4CC2FF', w: 0.5, swatch: true}, {c: 'https://github.com/notch', w: 1, link: true},
	];
	return (
		<>
			<Tabs active="Clipboard" />
			<Pad>
				<Enter at={d} style={{display: 'flex', alignItems: 'center', gap: 20}}>
					<div style={{fontFamily: LIGHT_FONT, fontSize: 32}}>Histórico</div>
					<div style={{color: t.faint, fontSize: 14}}>4 itens</div>
					<div style={{flex: 1}} />
					{['Pausar', 'Limpar'].map((b) => <div key={b} style={{background: t.tile, borderRadius: 8, height: 38, padding: '0 20px', display: 'grid', placeItems: 'center', fontSize: 14}}>{b}</div>)}
				</Enter>
				<div style={{display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 10, marginTop: 14}}>
					{items.slice(0, 2).map((it, i) => (
						<Enter key={i} at={d + 6 + i * 5}>
							<Tile bg={sel === i ? t.tileHi : undefined} style={{height: 82, padding: '12px 14px', fontSize: 14, boxSizing: 'border-box', outline: sel === i ? `2px solid ${t.accent}` : 'none'}}>{it.c}</Tile>
						</Enter>
					))}
				</div>
				<div style={{display: 'grid', gridTemplateColumns: '0.5fr 1.5fr', gap: 10, marginTop: 10}}>
					<Enter at={d + 16}>
						<Tile bg={t.accent} style={{height: 82, padding: '12px 14px', fontSize: 14, color: t.onAccent, display: 'flex', alignItems: 'flex-end', boxSizing: 'border-box', outline: sel === 2 ? `2px solid ${t.text}` : 'none'}}>#4CC2FF</Tile>
					</Enter>
					<Enter at={d + 21}>
						<Tile style={{height: 82, padding: '12px 14px', fontSize: 14, color: t.accent, boxSizing: 'border-box', outline: sel === 3 ? `2px solid ${t.accent}` : 'none'}}>https://github.com/notch</Tile>
					</Enter>
				</div>
			</Pad>
		</>
	);
};

/* ---------- CONTROLS ---------- */
export const ControlsPage: React.FC<{d?: number; vol: number; dark: boolean; batt: number; keep?: boolean}> = ({d = 0, vol, dark, batt, keep = false}) => {
	const t = useT();
	const tools: [string, string][] = [['shot', 'Captura de tela'], ['camera', 'Gravar tela'], ['printer', 'Imprimir tela'], ['lock', 'Bloquear PC'], ['gear', 'Ajustes'], ['pulse', 'Gerenc. de Tarefas'], ['calc', 'Calculadora'], ['trash', 'Esvaziar lixeira'], ['monitor', 'Suspender tela']];
	return (
		<>
			<Tabs active="Controls" />
			<Pad style={{display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12}}>
				<div style={{display: 'grid', gridTemplateRows: '1fr 108px', gap: 12}}>
					<Enter at={d}>
						<Tile style={{height: '100%', padding: '0 22px', boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'center', gap: 16}}>
							<div style={{display: 'flex', gap: 12, alignItems: 'center', fontSize: 15, color: t.dim}}><Icon n="vol" size={22} color={t.dim} /> Volume <span style={{marginLeft: 6}}>{Math.round(vol * 100)}%</span></div>
							<div style={{height: 5, borderRadius: 5, background: 'rgba(255,255,255,.18)', position: 'relative'}}>
								<div style={{width: `${vol * 100}%`, height: '100%', borderRadius: 5, background: t.accent}} />
								<div style={{position: 'absolute', left: `calc(${vol * 100}% - 7px)`, top: -5, width: 14, height: 14, borderRadius: 14, background: '#fff'}} />
							</div>
						</Tile>
					</Enter>
					<div style={{display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12}}>
						<Enter at={d + 6}>
							<Tile bg={dark ? t.accent : undefined} style={{height: '100%', padding: 14, boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', color: dark ? t.onAccent : t.text}}>
								<Icon n="moon" size={22} color={dark ? t.onAccent : t.text} /><span style={{fontSize: 14, fontWeight: 600}}>Modo escuro</span>
							</Tile>
						</Enter>
						<Enter at={d + 10}>
							<Tile bg={keep ? t.accent : undefined} style={{height: '100%', padding: 14, boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'space-between', color: keep ? t.onAccent : t.text}}>
								<Icon n="power" size={22} color={keep ? t.onAccent : t.text} /><span style={{fontSize: 14, fontWeight: keep ? 600 : 400}}>Manter ativo</span>
							</Tile>
						</Enter>
					</div>
				</div>
				<div style={{display: 'grid', gridTemplateColumns: '1fr 1fr 1fr', gridTemplateRows: '64px 1fr 1fr 1fr', gap: 10}}>
					<Enter at={d + 3} style={{gridColumn: '1 / 4'}}>
						<Tile style={{height: '100%', padding: '10px 18px', boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'center', gap: 8}}>
							<div style={{display: 'flex', justifyContent: 'space-between', fontSize: 14, color: t.dim}}><span>Bateria</span><span style={{color: t.text}}>{Math.round(batt)}%</span></div>
							<div style={{height: 5, borderRadius: 5, background: 'rgba(255,255,255,.18)'}}><div style={{width: `${batt}%`, height: '100%', borderRadius: 5, background: t.accent}} /></div>
						</Tile>
					</Enter>
					{tools.map(([ic, lb], i) => (
						<Enter key={lb} at={d + 8 + i * 2}>
							<Tile style={{height: '100%', padding: '10px 12px', boxSizing: 'border-box', display: 'flex', flexDirection: 'column', justifyContent: 'space-between'}}>
								<Icon n={ic} size={20} /><span style={{fontSize: 13}}>{lb}</span>
							</Tile>
						</Enter>
					))}
				</div>
			</Pad>
		</>
	);
};

export const Swatches: React.FC<{sel: number; at?: number}> = ({sel, at = 0}) => {
	const t = useT();
	return (
		<div style={{display: 'flex', gap: 22}}>
			{ACCENTS.map((c, i) => <SwatchDot key={c} c={c} on={i === sel} at={at + i * 4} ring={t.light ? '#111' : '#fff'} />)}
		</div>
	);
};
const SwatchDot: React.FC<{c: string; on: boolean; at: number; ring: string}> = ({c, on, at, ring}) => {
	const p = useSpr(at, 14, 160);
	return (
		<div style={{width: 76, height: 76, borderRadius: 22, background: c, opacity: clamp01(p * 1.5), transform: `scale(${(0.5 + 0.5 * p) * (on ? 1.08 : 1)})`, outline: on ? `4px solid ${ring}` : 'none', outlineOffset: 4}} />
	);
};
