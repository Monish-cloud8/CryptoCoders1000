/**
 * OrbitImages — adapted from React Bits (reactbits.dev), component by
 * Dominik Koch (https://x.com/dominik-koch). The path geometry and the
 * motion-value animation are the library's, kept verbatim; the one change
 * is `items`, which takes ready-made nodes (the gate's agent tiles) instead
 * of image URLs, because FlagForge AI's orbit carries its own vector marks
 * rather than fetched images.
 *
 * Styles live in styles.css under `.orbit-*`, so the values answer to the
 * design tokens like everything else on this surface.
 */

import { useMemo, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { motion, useMotionValue, useTransform, animate } from "motion/react";

function generateEllipsePath(cx: number, cy: number, rx: number, ry: number) {
  return `M ${cx - rx} ${cy} A ${rx} ${ry} 0 1 0 ${cx + rx} ${cy} A ${rx} ${ry} 0 1 0 ${cx - rx} ${cy}`;
}

function generateCirclePath(cx: number, cy: number, r: number) {
  return generateEllipsePath(cx, cy, r, r);
}

type OrbitShape =
  | "circle"
  | "ellipse"
  | "custom";

interface OrbitImagesProps {
  /** Ready-made nodes riding the path, in riding order. */
  items: ReactNode[];
  shape?: OrbitShape;
  /**
   * Width of the design coordinate space. With `responsive`, the drawing
   * scales to the container, so setting this to the container's own width
   * makes design pixels real pixels.
   */
  baseWidth?: number;
  radiusX?: number;
  radiusY?: number;
  radius?: number;
  customPath?: string;
  /** Rotation of the whole path, degrees. */
  rotation?: number;
  /** Seconds for one complete orbit. */
  duration?: number;
  /** Size of each riding item, in design pixels. */
  itemSize?: number;
  direction?: "normal" | "reverse";
  /** Distribute the items evenly around the path. */
  fill?: boolean;
  className?: string;
  /** Freezes the orbit — reduced motion, or a paused surface. */
  paused?: boolean;
  /** Rendered at the centre of the orbit. */
  centerContent?: ReactNode;
}

function OrbitItem({
  item,
  index,
  totalItems,
  path,
  itemSize,
  rotation,
  progress,
  fill,
}: {
  item: ReactNode;
  index: number;
  totalItems: number;
  path: string;
  itemSize: number;
  rotation: number;
  progress: ReturnType<typeof useMotionValue<number>>;
  fill: boolean;
}) {
  const itemOffset = fill ? (index / totalItems) * 100 : 0;

  const offsetDistance = useTransform(progress, (p) => {
    const offset = (((p + itemOffset) % 100) + 100) % 100;
    return `${offset}%`;
  });

  return (
    <motion.div
      className="orbit-item"
      style={{
        width: itemSize,
        height: itemSize,
        offsetPath: `path("${path}")`,
        offsetRotate: "0deg",
        offsetAnchor: "center center",
        offsetDistance,
      }}
    >
      {/* Full-size wrapper: a percentage-sized rider resolves against this
          box, and an auto-height wrapper would collapse it to its content. */}
      <div
        style={{
          transform: `rotate(${-rotation}deg)`,
          width: "100%",
          height: "100%",
        }}
      >
        {item}
      </div>
    </motion.div>
  );
}

export default function OrbitImages({
  items,
  shape = "circle",
  baseWidth = 400,
  radiusX = 700,
  radiusY = 170,
  radius = 300,
  customPath,
  rotation = 0,
  duration = 45,
  itemSize = 44,
  direction = "normal",
  fill = true,
  className = "",
  paused = false,
  centerContent,
}: OrbitImagesProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [scale, setScale] = useState<number | null>(null);

  const designCenterX = baseWidth / 2;
  const designCenterY = baseWidth / 2;

  const path = useMemo(() => {
    switch (shape) {
      case "ellipse":
        return generateEllipsePath(designCenterX, designCenterY, radiusX, radiusY);
      case "custom":
        return customPath || generateCirclePath(designCenterX, designCenterY, radius);
      case "circle":
      default:
        return generateCirclePath(designCenterX, designCenterY, radius);
    }
  }, [shape, customPath, designCenterX, designCenterY, radiusX, radiusY, radius]);

  useLayoutEffect(() => {
    if (!containerRef.current) return;
    const updateScale = () => {
      if (!containerRef.current) return;
      setScale(containerRef.current.clientWidth / baseWidth);
    };
    updateScale();
    const observer = new ResizeObserver(updateScale);
    observer.observe(containerRef.current);
    return () => observer.disconnect();
  }, [baseWidth]);

  const progress = useMotionValue(0);

  useEffect(() => {
    if (paused) return;
    const controls = animate(progress, direction === "reverse" ? -100 : 100, {
      duration,
      ease: "linear",
      repeat: Infinity,
      repeatType: "loop",
    });
    return () => controls.stop();
  }, [progress, duration, direction, paused]);

  return (
    <div
      ref={containerRef}
      className={`orbit-container ${className}`}
      style={{ width: "100%", height: "100%" }}
      aria-hidden="true"
    >
      <div
        className="orbit-scaling-container orbit-scaling-container--responsive"
        style={{
          width: baseWidth,
          height: baseWidth,
          transform:
            scale !== null ? `translate(-50%, -50%) scale(${scale})` : undefined,
          visibility: scale === null ? "hidden" : undefined,
        }}
      >
        <div
          className="orbit-rotation-wrapper"
          style={{ transform: `rotate(${rotation}deg)` }}
        >
          {items.map((item, index) => (
            <OrbitItem
              key={index}
              item={item}
              index={index}
              totalItems={items.length}
              path={path}
              itemSize={itemSize}
              rotation={rotation}
              progress={progress}
              fill={fill}
            />
          ))}
        </div>
      </div>

      {centerContent ? (
        <div className="orbit-center-content">{centerContent}</div>
      ) : null}
    </div>
  );
}
