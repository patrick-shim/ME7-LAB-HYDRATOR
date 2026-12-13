/** The app's own mark: a shield holding a drop. Never a Microsoft icon. */
export function Logo({ size = 36 }: { size?: number }) {
  return <svg className="logo" width={size} height={size} viewBox="0 0 40 40" aria-hidden="true">
    <defs>
      <linearGradient id="logo-edge" x1="5" y1="4" x2="35" y2="36" gradientUnits="userSpaceOnUse">
        <stop offset="0" stopColor="#3d8bff" />
        <stop offset="0.55" stopColor="#9d7bff" />
        <stop offset="1" stopColor="#f5b32e" />
      </linearGradient>
      <linearGradient id="logo-drop" x1="20" y1="11" x2="20" y2="30" gradientUnits="userSpaceOnUse">
        <stop offset="0" stopColor="#9fcbff" />
        <stop offset="1" stopColor="#3d8bff" />
      </linearGradient>
    </defs>
    <path d="M20 3.6 33.6 9v10.1c0 8.4-5.9 14.4-13.6 17.2C12.3 33.5 6.4 27.5 6.4 19.1V9L20 3.6Z" fill="#0d1b33" stroke="url(#logo-edge)" strokeWidth="2.2" strokeLinejoin="round" />
    <path d="M20 11.2c-3.5 4.7-6.1 8.2-6.1 11.5a6.1 6.1 0 0 0 12.2 0c0-3.3-2.6-6.8-6.1-11.5Z" fill="url(#logo-drop)" />
    <path d="M17.2 23.4a2.9 2.9 0 0 0 2.7 2.7" stroke="#eaf3ff" strokeWidth="1.4" strokeLinecap="round" fill="none" opacity="0.85" />
  </svg>;
}
