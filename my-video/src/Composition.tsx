import {
  AbsoluteFill,
  Composition,
  Easing,
  Img,
  Interactive,
  interpolate,
  staticFile,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";
import "@fontsource/bodoni-moda/latin-800.css";
import "@fontsource/bodoni-moda/latin-600-italic.css";

export const MyComposition = () => (
  <Composition
    id="TandasLibre"
    component={TitleCard}
    width={1920}
    height={1080}
    durationInFrames={300}
    fps={30}
  />
);

const ease = {
  easing: Easing.bezier(0.65, 0, 0.25, 1),
  extrapolateLeft: "clamp",
  extrapolateRight: "clamp",
} as const;

const TitleCard = () => (
  <AbsoluteFill
    style={{
      background: "radial-gradient(ellipse at 38% 40%, #fffcf1, #f8e6d7)",
    }}
  >
    <Lettering />
    <Vinyl />
  </AbsoluteFill>
);

const Lettering = () => {
  const t = useCurrentFrame() / useVideoConfig().fps;
  const reveal = (delay: number) =>
    interpolate(
      t,
      [0.65 + delay, 1.9 + delay, 8.35 - delay, 9.35 - delay],
      [0, 1, 1, 0],
      ease,
    );
  return (
    <div
      style={{
        position: "absolute",
        left: 155,
        top: 264,
        fontFamily: "Bodoni Moda",
        lineHeight: 1.04,
        letterSpacing: "-0.065em",
        fontSize: 252,
      }}
    >
      <div style={{ overflow: "hidden" }}>
        <Interactive.Div
          name="First line"
          style={{
            color: "#2c194a",
            fontWeight: 800,
            paddingRight: 40,
            transform: `translateY(${110 * (1 - reveal(0))}%)`,
          }}
        >
          Tandas
        </Interactive.Div>
      </div>
      <div style={{ overflow: "hidden", marginLeft: 152 }}>
        <Interactive.Div
          name="Second line"
          style={{
            color: "#cb1168",
            fontWeight: 600,
            fontStyle: "italic",
            fontSize: 274,
            paddingRight: 52,
            transform: `translateY(${110 * (1 - reveal(0.32))}%)`,
          }}
        >
          Libre
        </Interactive.Div>
      </div>
    </div>
  );
};

const Vinyl = () => {
  const t = useCurrentFrame() / useVideoConfig().fps;
  const slide = interpolate(t, [0.2, 1.85, 8.15, 9.8], [0, 1, 1, 0], ease);
  const angle = 108 * t;
  return (
    <Interactive.Div
      name="Vinyl"
      style={{
        position: "absolute",
        left: 350 + slide * 712,
        top: -70,
        width: 1220,
        height: 1220,
        borderRadius: "50%",
        boxShadow: "-20px 34px 50px #38123840, inset 0 0 0 8px #120f19",
        background: `repeating-radial-gradient(circle,transparent 0 3px,#ffffff17 4px,#0005 5px,transparent 6px),
        repeating-conic-gradient(from ${angle + 20}deg,#16131e,#40394a 35deg,#13111a 76deg,#211729 130deg,#16131e 180deg)`,
      }}
    >
      {[254, 265, 366, 372, 482, 488, 584, 595].map((radius) => (
        <div
          key={radius}
          style={{
            position: "absolute",
            inset: 610 - radius,
            borderRadius: "50%",
            border: "4px solid #090812aa",
          }}
        />
      ))}
      <div
        style={{
          position: "absolute",
          inset: 381,
          borderRadius: "50%",
          background: "#fff4df",
          boxShadow:
            "0 0 0 8px #11101a, inset 0 0 0 10px #d71773, inset 0 0 0 16px #fff4df, inset 0 0 0 19px #361850",
          transform: `rotate(${angle}deg)`,
        }}
      >
        <Img
          src={staticFile("dj.png")}
          style={{
            position: "absolute",
            inset: 78,
            width: 302,
            height: 302,
            objectFit: "contain",
          }}
        />
      </div>
      <div
        style={{
          position: "absolute",
          inset: 599,
          borderRadius: "50%",
          background: "#221634",
          boxShadow: "0 0 0 3px #fff4df",
        }}
      />
    </Interactive.Div>
  );
};
