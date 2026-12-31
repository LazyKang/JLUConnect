<template>
  <svg class="campus-art" viewBox="0 0 540 218" preserveAspectRatio="none" aria-hidden="true">
    <defs>
      <linearGradient id="facade" x2="0" y2="1">
        <stop stop-color="#fffef2" />
        <stop offset="1" stop-color="#eddbc3" />
      </linearGradient>
      <linearGradient id="sunlit" x2="0" y2="1">
        <stop stop-color="#fff3bd" />
        <stop offset="1" stop-color="#ffeccc" stop-opacity=".65" />
      </linearGradient>
      <linearGradient id="lake" x2=".1" y2="1">
        <stop stop-color="#96d7df" />
        <stop offset="1" stop-color="#538fce" />
      </linearGradient>
      <linearGradient id="leaves" x2=".4" y2="1">
        <stop stop-color="#66b897" />
        <stop offset="1" stop-color="#245d76" />
      </linearGradient>
      <pattern id="windows" width="17" height="17" patternUnits="userSpaceOnUse">
        <rect x="3" y="2" width="10" height="11" rx=".7" fill="#48719a" />
        <path d="M8 2v11M3 6h10" stroke="#c4d9de" stroke-width=".9" />
        <path d="M2 14h12" stroke="white" stroke-width="2" />
      </pattern>
      <g id="poplar">
        <path d="M0 0V-54" fill="none" stroke="#2d5369" stroke-width="2" />
        <path d="M0-67Q-8-53-7-40Q-15-17 0-10Q14-16 7-41Q7-54 0-67" fill="url(#leaves)" />
        <path d="M0-56V-4l6-25-6 6-6-15 6 9" fill="#24576d" opacity=".45" />
      </g>
      <g id="bush">
        <path d="M-22 0q-10-22 6-23Q-13-38 3-35Q18-34 18-21Q31-18 23 0" fill="url(#leaves)" />
        <path d="M-20-4Q0-13 8-33Q24-32 19-20Q31-18 23 0H-20Z" fill="#205776" opacity=".45" />
        <path d="M-1 1V-22M-1-10l-8-9m8 4 10-9" stroke="#254e66" stroke-width="1.6" />
      </g>
      <g id="wing">
        <rect width="134" height="60" fill="#d48d73" />
        <rect x="3" y="5" width="128" height="47" fill="url(#windows)" />
        <path d="M-3 0H137L126-9H7Z" fill="#475b7c" />
        <path d="M-4 0h142M0 54h134M16 1v52M66 1v52M117 1v52" stroke="#ffedcf" stroke-width="3" />
        <rect y="56" width="134" height="6" fill="#b48878" />
      </g>
      <g id="building">
        <use href="#wing" x="166" y="119" />
        <use href="#wing" x="366" y="119" />
        <path d="M271 113H397V180H271Z" fill="#b57464" />
        <path d="M273 116h121v54H273Z" fill="url(#windows)" />
        <path d="M306 56h56v101h-56Z" fill="url(#facade)" />
        <path d="M349 57h13v78h-13z" fill="#d6ac8e" />
        <path d="M300 59l12-10h45l11 10Z" fill="#45597b" />
        <path d="M304 59h60M303 92h61" stroke="#ffefd8" stroke-width="4" />
        <path d="M320 48v-9h26v9" fill="#f9e3c4" />
        <path d="M317 40l16-10 17 10Z" fill="#495879" />
        <path d="M333 13v19" stroke="#6b6271" stroke-width="1.7" />
        <path d="M334 13q9-4 20 1v9q-9-5-20-1Z" fill="#e85854" />
        <circle cx="333" cy="76" r="12" fill="#b98e78" />
        <circle cx="333" cy="76" r="10" fill="#fff9e8" stroke="#445577" stroke-width="1.5" />
        <path d="M333 69v7l5 2" fill="none" stroke="#3d5776" stroke-linecap="round" stroke-width="1.8" />
        <path d="M319 95v16m8-16v16m12-16v16m8-16v16" stroke="#576889" stroke-width="4" />
        <path d="M261 114l23-13h100l20 13Z" fill="#475575" />
        <path d="M263 114h140M265 171h135" stroke="#fff0d6" stroke-width="4" />
        <path d="M285 121l48-23 49 23Z" fill="#f2d8b2" stroke="#fff8dc" stroke-width="4" />
        <path d="M297 123h73v52h-73Z" fill="#3d5b78" />
        <path d="M295 117h76v10h-76Z" fill="#f8e6c9" />
        <rect
          v-for="i in 6"
          :key="i"
          :x="296 + (i - 1) * 13.8"
          y="126"
          width="6"
          height="48"
          fill="url(#facade)"
        />
        <path d="M291 173h85m-89 4h93m-97 4h101" stroke="#fff1da" stroke-width="3" />
      </g>
    </defs>
    <circle cx="442" cy="52" r="36" fill="url(#sunlit)" />
    <g fill="#fff" opacity=".73">
      <path d="M379 78q5-11 19-7c8-23 38-24 47-4q20-13 31 2q21-5 24 9Z" />
      <path d="M75 89q14-15 30-9c7-21 37-24 47-7q17-10 28 7q12-4 22 9Z" opacity=".65" />
      <path d="M180 38q9-8 20-6c9-13 25-12 34 0q14-4 28 6Z" opacity=".75" />
    </g>
    <g fill="none" stroke="#305c93" stroke-linecap="round" stroke-width="1.7">
      <path d="M231 60q7 0 11 6q1-5 9-8M265 40q7 0 9 5q3-6 9-6M279 62q5 0 7 4q2-5 6-5" />
    </g>
    <path
      d="M0 123Q116 112 174 128Q220 108 249 112Q376 134 453 105Q521 74 554 100V190H0"
      fill="#669ace"
    />
    <path d="M0 131Q111 154 185 132Q268 117 359 148Q452 125 548 116V186H0" fill="#4f89ac" />
    <use href="#building" />
    <g>
      <use href="#poplar" x="176" y="181" />
      <use href="#poplar" x="190" y="179" />
      <use href="#poplar" x="473" y="182" />
      <use href="#poplar" x="486" y="176" />
    </g>
    <path d="M0 177q158-32 292 4h88q98-18 162-16v24H0" fill="#5a967c" />
    <rect y="186" width="540" height="34" fill="url(#lake)" />
    <use href="#building" transform="translate(0 268) scale(1 -.45)" opacity=".25" />
    <path
      d="M0 186H540M183 194h76m18 13h60m13-15h84m-70 10h62m-7 11h45m-176-15h28"
      stroke="#dbf6ef"
      stroke-width="1.7"
      stroke-linecap="round"
      opacity=".75"
    />
    <use
      v-for="(p, i) in [85, 120, 164, 194, 230, 261, 406, 438, 467, 505, 533]"
      :key="i"
      href="#bush"
      :transform="'translate(' + p + ',182) scale(' + (0.52 + (i % 3) * 0.27) + ')'"
    />
    <path d="M29 195q114-16 207 23H0Zm511-8q-47 7-105 31h105Z" fill="#245472" />
    <path
      d="M555 180q-28-12-24-47t-7-42m6 43-32-29m32 13 16-31"
      fill="none"
      stroke="#25455d"
      stroke-width="7"
    />
    <g fill="#286a6d">
      <circle cx="496" cy="93" r="23" />
      <circle cx="515" cy="78" r="25" />
      <circle cx="543" cy="72" r="29" />
      <circle cx="539" cy="104" r="25" />
    </g>
    <g fill="#509978">
      <circle cx="490" cy="80" r="17" />
      <circle cx="510" cy="65" r="19" />
      <circle cx="536" cy="56" r="26" />
    </g>
  </svg>
</template>
