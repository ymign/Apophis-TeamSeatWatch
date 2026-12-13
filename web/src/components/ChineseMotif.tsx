/**
 * 极简宋韵水墨远山与竹影装饰纹样：
 * 仅以极低透明度置于卷首画幅右下角，营造清新自然留白意境，不干扰核心数据阅读。
 */
export function InkLandscapeMotif() {
  return (
    <svg
      className="tsw-ink-motif"
      viewBox="0 0 360 120"
      fill="none"
      aria-hidden="true"
      preserveAspectRatio="xMaxYMax slice"
    >
      {/* 远山层峦 */}
      <path
        d="M35 120 C88 74, 146 82, 198 54 C248 28, 294 58, 360 36 L360 120 Z"
        fill="currentColor"
        opacity="0.45"
      />
      <path
        d="M115 120 C168 88, 218 96, 266 72 C304 54, 332 74, 360 62 L360 120 Z"
        fill="currentColor"
        opacity="0.72"
      />
      {/* 一枝清竹 */}
      <path
        d="M306 120 C308 86, 314 54, 326 14"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
        opacity="0.9"
      />
      <path
        d="M312 68 C295 56, 282 54, 270 57 C284 65, 298 69, 312 68 Z"
        fill="currentColor"
        opacity="0.85"
      />
      <path
        d="M318 46 C332 34, 344 30, 354 31 C342 40, 330 45, 318 46 Z"
        fill="currentColor"
        opacity="0.85"
      />
      <path
        d="M322 30 C307 20, 296 17, 286 19 C297 26, 309 30, 322 30 Z"
        fill="currentColor"
        opacity="0.78"
      />
      {/* 一轮极淡素月 */}
      <circle cx="242" cy="28" r="11" stroke="currentColor" strokeWidth="1.2" opacity="0.55" />
    </svg>
  );
}
