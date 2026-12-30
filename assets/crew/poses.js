(function () {
  "use strict";

  const TAU = 2 * Math.PI;
  const SVG_NS = "http://www.w3.org/2000/svg";
  const partsBySvg = new WeakMap();

  function smooth(from, to, value) {
    const x = Math.max(0, Math.min(1, (value - from) / (to - from)));
    return x * x * (3 - 2 * x);
  }

  function pulse(from, to, value) {
    const x = Math.max(0, Math.min(1, (value - from) / (to - from)));
    return Math.sin(Math.PI * x);
  }

  function addLayer(svg, parent, id, markup) {
    let layer = svg.querySelector("#" + id);
    if (!layer) {
      layer = svg.ownerDocument.createElementNS(SVG_NS, "g");
      layer.id = id;
      layer.innerHTML = markup;
      parent.appendChild(layer);
    }
    return layer;
  }

  function catParts(svg) {
    if (partsBySvg.has(svg)) return partsBySvg.get(svg);

    const parts = Object.fromEntries(
      ["cat", "tail", "body", "head", "ear-left", "ear-right", "eyes", "mouth", "bowtie",
        "arm-left", "arm-right", "sign-yellow", "sign-blue", "foot-left", "foot-right"]
        .map(key => {
          const node = svg.querySelector("#" + (key === "cat" ? key : "cat-" + key));
          const [x, y] = node.getAttribute("data-p").split(" ").map(Number);
          return [key, { node, x, y }];
        }),
    );
    const root = parts.cat.node;
    parts.shoulders = addLayer(svg, root, "cat-shoulders", '<path fill="none"/>');
    root.insertBefore(parts.shoulders, parts["arm-left"].node);
    parts.dots = addLayer(svg, root, "cat-wait-dots", `
      <path d="M906 93H989A32 32 0 0 1 989 157H919L878 173L888 149A32 32 0 0 1 906 93Z"
        fill="#674331" stroke="none"/>
      <g fill="#fff4de" stroke="none">
        <circle cx="908" cy="125" r="10.5"/><circle cx="947" cy="125" r="10.5"/><circle cx="986" cy="125" r="10.5"/>
      </g>`);
    parts.arrow = addLayer(svg, root, "cat-retry-arrow", `
      <path d="M918 40C924 18 954 9 975 26C980 30 982 36 984 43M965 39L984 46L993 28"
        fill="none" stroke="#457f86" stroke-width="16"/>`);
    parts.stars = addLayer(svg, root, "cat-done-stars", `
      <g fill="#fbd95f" stroke="#98602b" stroke-width="5">
        <path d="M530 9Q532 33 554 35Q532 39 530 61Q526 39 505 35Q527 31 530 9Z" transform="translate(-7 -10)"/>
        <path d="M756 -8Q759 18 785 22Q759 26 756 50Q752 26 727 22Q752 18 756 -8Z"/>
        <path d="M983 -6Q986 17 1007 20Q986 23 983 46Q979 23 958 20Q979 17 983 -6Z" transform="translate(7 -10)"/>
      </g>`);
    parts.alert = addLayer(svg, root, "cat-error-alert", `
      <path d="M928 62C930 51 952 54 951 65L941 124C940 133 923 132 923 122Z"
        fill="#b2372b" stroke="#92271f" stroke-width="6"/>
      <circle cx="928" cy="155" r="15" fill="#b2372b" stroke="#92271f" stroke-width="6"/>`);
    parts.quietMouth = addLayer(svg, parts.head.node, "cat-wait-mouth", `
      <path d="M741 212C748 217 763 218 773 211" stroke-width="7" fill="none"/>
      <path d="M752 193H763L757 199Z" fill="#502713" stroke-width="4"/>`);
    parts.worry = addLayer(svg, parts.head.node, "cat-error-mouth", `
      <path d="M739 224C746 210 763 208 775 222M713 185L731 178M782 178L800 186"
        stroke-width="7" fill="none"/>
      <path d="M752 193H763L757 199Z" fill="#502713" stroke-width="4"/>`);
    partsBySvg.set(svg, parts);
    return parts;
  }

  function rotate(part, angle, x = 0, y = 0) {
    part.node.setAttribute("transform", `translate(${x} ${y}) rotate(${angle} ${part.x} ${part.y})`);
  }

  function scale(part, x, y) {
    part.node.setAttribute("transform",
      `translate(${part.x} ${part.y}) scale(${x} ${y}) translate(${-part.x} ${-part.y})`);
  }

  function turned(part, angle, x, y, dy = 0) {
    const a = angle * Math.PI / 180;
    return [
      part.x + (x - part.x) * Math.cos(a) - (y - part.y) * Math.sin(a),
      part.y + (x - part.x) * Math.sin(a) + (y - part.y) * Math.cos(a) + dy,
    ];
  }

  function show(layer, opacity, transform = "") {
    layer.setAttribute("opacity", opacity);
    layer.setAttribute("transform", transform);
  }

  function poseCat(svg, action, t) {
    const parts = catParts(svg);
    const phase = TAU * t;
    const breath = (1 - Math.cos(phase)) / 2;
    let x = 0, y = 0, lean = 0, head = Math.sin(phase) * 2, nod = 0;
    let left = 0, right = 0, tail = 11 * Math.sin(phase - .45), feet = 0;
    let leftEar = 0, rightEar = 0, blink = 1, mouth = .62;
    let dots = 0, arrow = 0, stars = 0, alert = 0, worry = 0;

    switch (action) {
      case "idle":
        y = -4 * breath;
        blink = 1 - .9 * pulse(.48, .57, t);
        break;
      case "start": {
        const lift = smooth(.13, .46, t);
        const overshoot = pulse(.37, .63, t);
        left = lift + .12 * overshoot;
        y = 9 * pulse(0, .21, t) - 16 * overshoot;
        head = -7 * lift;
        tail = -18 * lift + 12 * pulse(.49, .83, t);
        leftEar = -4 * lift;
        mouth = .92;
        break;
      }
      case "work": {
        const beat = Math.cos(phase);
        left = smooth(-.35, .76, beat);
        right = smooth(-.35, .76, -beat);
        y = -9 * beat * beat;
        lean = -5 * beat;
        head = 11 * beat;
        tail = -15 * Math.sin(phase);
        mouth = .8 + .2 * beat * beat;
        blink = 1 - .85 * pulse(.23, .29, t);
        break;
      }
      case "wait":
        y = 6 + 4 * breath;
        nod = 12 + 4 * breath;
        head = -9 - 3 * breath;
        leftEar = -4;
        rightEar = 5;
        tail = -24 + 5 * Math.sin(phase);
        blink = .56 - .43 * pulse(.59, .72, t);
        dots = 1;
        break;
      case "retry": {
        const duck = pulse(.01, .37, t);
        const lift = smooth(.30, .66, t);
        right = lift + .1 * pulse(.53, .77, t);
        x = -3 * lift;
        y = 9 * duck - 11 * pulse(.32, .77, t);
        lean = -4 * duck + 2 * lift;
        head = -13 * duck + 11 * lift;
        nod = 6 * duck;
        tail = -18 * duck + 15 * lift;
        blink = 1 - .8 * pulse(.12, .23, t);
        mouth = .65 + .35 * lift;
        arrow = smooth(.30, .53, t);
        break;
      }
      case "done": {
        const crouch = pulse(.02, .24, t);
        const jump = pulse(.23, .66, t);
        const rebound = pulse(.67, .9, t);
        left = smooth(.08, .32, t);
        right = smooth(.11, .35, t);
        y = 15 * crouch - 64 * jump - 21 * rebound;
        head = -8 * jump + 3 * rebound;
        tail = 17 * jump + 8 * rebound;
        feet = 15 * jump;
        blink = 1 - .86 * pulse(.32, .54, t);
        mouth = 1;
        stars = smooth(.22, .35, t);
        break;
      }
      case "error": {
        const recoil = pulse(.06, .32, t);
        const tilt = smooth(.12, .43, t);
        x = -14 * recoil + 11 * pulse(.28, .51, t);
        y = -12 * recoil + 8 * tilt;
        head = -13 * recoil + 12 * tilt;
        nod = 5 * tilt;
        leftEar = -9 * tilt;
        rightEar = 8 * tilt;
        tail += (11 * recoil - 25) * smooth(0, .16, t);
        blink = 1 - .8 * pulse(.11, .21, t);
        worry = t >= 1 / 35 ? 1 : 0;
        alert = smooth(.04, .19, t);
        break;
      }
    }

    if (action === "start" || action === "retry") {
      const blend = smooth(.71, 1, t);
      if (action === "retry") {
        right *= 1 - smooth(.69, .88, t);
        left = smooth(.8, 1, t);
        arrow *= 1 - blend;
        x *= 1 - blend;
      }
      y += (-9 - y) * blend;
      head += (11 - head) * blend;
      lean += (-5 - lean) * blend;
      tail *= 1 - blend;
      leftEar *= 1 - blend;
      mouth += (1 - mouth) * blend;
    }

    const { cat, eyes } = parts;
    cat.node.setAttribute("transform",
      `translate(${x} ${y}) rotate(${lean} ${cat.x} ${cat.y}) translate(757 214) scale(1.07) translate(-757 -214)`);
    rotate(parts.body, .35 * lean);
    rotate(parts.head, head, 0, nod);
    const [headLeftX, headLeftY] = turned(parts.head, head, 652, 205, nod);
    const [headRightX, headRightY] = turned(parts.head, head, 861, 205, nod);
    const [bodyLeftX, bodyLeftY] = turned(parts.body, .35 * lean, 640, 241);
    const [bodyRightX, bodyRightY] = turned(parts.body, .35 * lean, 870, 241);
    parts.shoulders.firstElementChild.setAttribute("d",
      `M${headLeftX} ${headLeftY}Q${headLeftX - 8} ${headLeftY + 13} ${bodyLeftX} ${bodyLeftY}
       M${headRightX} ${headRightY}Q${headRightX + 7} ${headRightY + 13} ${bodyRightX} ${bodyRightY}`);
    rotate(parts.tail, tail);
    rotate(parts["ear-left"], leftEar);
    rotate(parts["ear-right"], rightEar);
    rotate(parts["foot-left"], -feet);
    rotate(parts["foot-right"], feet);
    rotate(parts.bowtie, head * .25);
    rotate(parts["arm-left"], -101 + 111 * left);
    rotate(parts["arm-right"], 101 - 111 * right);
    scale(eyes, 1, blink);
    scale(parts.mouth, 1, mouth);

    for (const [sign, lift, side] of [[parts["sign-yellow"], left, 1], [parts["sign-blue"], right, -1]]) {
      const size = smooth(.40, .88, lift);
      const wrist = side * 68 * (1 - lift);
      sign.node.setAttribute("transform",
        `translate(${sign.x} ${sign.y}) rotate(${wrist}) scale(${size}) translate(${-sign.x} ${-sign.y})`);
      sign.node.setAttribute("opacity", size < .26 ? 0 : 1);
    }
    parts.mouth.node.setAttribute("opacity", 1 - Math.max(dots, worry));
    show(parts.quietMouth, dots);
    show(parts.worry, worry);
    show(parts.dots, dots);
    for (const [index, dot] of [...parts.dots.lastElementChild.children].entries()) {
      const bob = Math.cos(phase - index * 1.3);
      dot.setAttribute("transform", `translate(0 ${-5 * bob})`);
    }
    show(parts.arrow, arrow, `translate(-20 -43) rotate(${-24 * (1 - arrow)} 955 30)`);
    show(parts.stars, stars, `translate(0 ${9 * (1 - stars) - y * .55})`);
    show(parts.alert, alert === 0 ? 0 : 1,
      `translate(936 114) scale(${alert}) translate(-936 -114)`);
  }

  const badges = {
    start: `<path d="M-30-43L41-4Q49 0 41 4L-30 43Q-39 47-39 37V-37Q-39-47-30-43Z"
      fill="#fbd95f" stroke="#98602b" stroke-width="8"/>`,
    wait: `<path d="M-36-30H34A29 29 0 0 1 34 28H-20L-61 42L-51 23A29 29 0 0 1-36-30Z"
      fill="#674331" stroke="none"/>
      <g fill="#fff4de" stroke="none">
        <circle cx="-35" cy="-1" r="9"/><circle cx="1" cy="-1" r="9"/><circle cx="37" cy="-1" r="9"/>
      </g>`,
    retry: `<path d="M-43 24C-51-2-27-30 1-28C19-27 31-17 37 0M6-1L40 10L51-21"
      fill="none" stroke="#457f86" stroke-width="13"/>`,
    done: `<g fill="#fbd95f" stroke="#98602b" stroke-width="5">
      <path d="M0-52Q4-12 44-8Q4-4 0 35Q-4-4-44-8Q-4-12 0-52Z"/>
      <path d="M-48 8Q-46 25-27 28Q-46 31-48 49Q-51 31-69 28Q-51 25-48 8Z"/>
    </g>`,
    error: `<path d="M-8-50C-7-60 15-57 15-48L7 10C6 19-9 19-9 10Z"
      fill="#b2372b" stroke="#92271f" stroke-width="5"/>
      <circle cx="-5" cy="41" r="14" fill="#b2372b" stroke="#92271f" stroke-width="5"/>`,
  };

  const paper = `<path d="M-47-59H24L47-36V59H-47Z" fill="#fff4de" stroke="#502713" stroke-width="9"/>
    <path d="M24-59V-36H47" fill="#ebd3ae" stroke="#502713" stroke-width="7"/>
    <path d="M-28-14H25M-28 5H25M-28 24H12" fill="none" stroke="#70432d" stroke-width="8"/>`;

  const mouthIds = { crab: "crabMouth", hedgehog: "hedgehog_mouth", squirrel: "squirrelMouth", firefly: "firefly-mouth" };

  function roleParts(svg, name) {
    if (partsBySvg.has(svg)) return partsBySvg.get(svg);

    const parts = Object.fromEntries([...svg.querySelectorAll("[data-p]")].map(node => {
      const [x, y] = node.getAttribute("data-p").split(" ").map(Number);
      return [node.id, { node, x, y }];
    }));
    const effects = Object.fromEntries(Object.entries(badges).map(([action, art]) =>
      [action, addLayer(svg, svg, name + "-motion-" + action, art)],
    ));
    const mouth = parts[mouthIds[name]];
    if (mouth) {
      parts.frown = addLayer(svg, mouth.node.parentElement, name + "-motion-frown",
        `<path d="M-16 14Q0-2 16 14M-4-6H4L0-2Z" fill="none" stroke-width="5"/>`);
    }
    if (name === "owl") {
      const lens = parts.glass.node;
      lens.querySelector('[r="55"]').setAttribute("fill", "#fff4e4");
      parts.lensPupil = addLayer(svg, lens, "owl-motion-pupil", `<circle cx="944" cy="787" r="13" fill="#512410" stroke="none"/>`);
      const reflection = lens.querySelector("path");
      lens.insertBefore(parts.lensPupil, reflection);
      reflection.setAttribute("stroke", "#fffdf8");
      reflection.setAttribute("stroke-width", "6");
    }
    if (name === "squirrel") {
      const jar = parts.jar.node;
      parts.jarPaper = addLayer(svg, jar, "squirrel-motion-jar-paper", paper);
      jar.insertBefore(parts.jarPaper, parts.jarFront.node);
    }
    const [x, y, width, height] = svg.getAttribute("viewBox").split(" ").map(Number);
    const rig = { parts, effects, centerX: x + width / 2, centerY: y + height / 2, badgeScale: width / 525 };
    partsBySvg.set(svg, rig);
    return rig;
  }

  function motion(action, t) {
    const phase = TAU * t;
    const rise = t => smooth(0, 1, t);
    const frame = {
      y: -2 * (1 - Math.cos(phase)), lean: Math.sin(phase) * 1.3, lift: .12,
      rhythm: 0, echo: 0, look: Math.sin(phase) * 1.4, hop: 0, bob: Math.sin(phase),
      blink: 1 - .87 * pulse(.51, .61, t), mark: 0, worry: 0,
    };

    switch (action) {
      case "start": {
        const lift = smooth(.12, .43, t);
        const bounce = pulse(.37, .65, t);
        Object.assign(frame, {
          y: 5 * pulse(0, .19, t) - 11 * bounce, lift: .12 + .88 * lift,
          rhythm: bounce, echo: pulse(.45, .73, t), lean: -3 * lift, look: -5 * lift,
          blink: 1, mark: smooth(.21, .42, t),
        });
        break;
      }
      case "work": {
        const rhythm = Math.sin(2 * phase);
        Object.assign(frame, {
          y: -3 - 5 * rhythm, lean: 4 * Math.sin(phase), lift: .61 + .30 * rhythm,
          rhythm, echo: Math.sin(2 * phase - .85), look: 6 * rhythm, blink: 1 - .87 * pulse(.72, .8, t),
        });
        break;
      }
      case "wait":
        Object.assign(frame, {
          y: 5 + 2 * (1 - Math.cos(phase)), lean: 2, lift: 0, look: 8 + 2 * Math.sin(phase),
          blink: .58 - .43 * pulse(.62, .73, t), mark: 1,
        });
        break;
      case "retry": {
        const sink = pulse(.03, .38, t);
        const lift = smooth(.26, .63, t);
        const bounce = pulse(.50, .75, t);
        Object.assign(frame, {
          y: 8 * sink - 10 * bounce, lean: 5 * sink - 4 * lift, lift: .12 - .12 * sink + .88 * lift,
          rhythm: -.70 * sink + bounce, echo: bounce, look: 12 * sink - 6 * lift,
          blink: 1 - .84 * pulse(.11, .23, t), mark: smooth(.29, .56, t),
        });
        break;
      }
      case "done": {
        const crouch = pulse(0, .25, t);
        const hop = pulse(.22, .66, t);
        const bounce = pulse(.68, .91, t);
        const lift = smooth(.11, .36, t);
        Object.assign(frame, {
          y: 8 * crouch - 27 * hop - 8 * bounce, lean: -3 * hop, lift: .12 + .88 * lift,
          rhythm: hop, echo: bounce, look: -8 * hop, hop, blink: 1 - .86 * pulse(.32, .47, t),
          mark: smooth(.24, .40, t),
        });
        break;
      }
      case "error": {
        const flinch = pulse(.03, .28, t);
        const worry = smooth(.07, .42, t);
        Object.assign(frame, {
          y: -8 * flinch + 7 * worry, lean: -4 * flinch + 2 * worry, lift: .12 * (1 - worry),
          rhythm: -flinch, echo: 0, look: -8 * flinch + 10 * worry, worry,
          blink: 1 - .86 * pulse(.10, .20, t), mark: smooth(.04, .24, t),
        });
        break;
      }
    }

    frame.bob *= ["idle", "work", "wait"].includes(action) ? 1 : rise(1 - t) * rise(t);
    // 開始和重試播完會直接接到工作列，先收回到工作第一格的姿勢。
    if ((action === "start" || action === "retry") && t > .76) {
      const work = motion("work", 0);
      const blend = smooth(.76, 1, t);
      for (const key of Object.keys(frame)) frame[key] = t === 1 ? work[key] : frame[key] + (work[key] - frame[key]) * blend;
    }
    frame.workBlend = action === "work" ? 1 :
      action === "start" || action === "retry" ? smooth(.76, 1, t) : 0;
    return frame;
  }

  const roles = {
    pelican: {
      badge: [377, 188], zoom: .96,
      pose(p, m, action) {
        const speaking = m.lift * (.36 + .64 * Math.max(0, m.echo));
        rotate(p.pelican_head, m.look, 0, 3 * m.worry);
        rotate(p.pelican_wing_left, -7 + 22 * m.lift + 6 * m.rhythm);
        rotate(p.pelican_wing_right, 5 - 20 * m.lift - 15 * m.echo);
        rotate(p.pelican_beak_upper, -11 * speaking);
        rotate(p.pelican_beak_lower, 27 * speaking - 3 * m.worry);
        rotate(p.pelican_tail, 6 * m.bob - 10 * m.lift);
        rotate(p.pelican_leg_left, 6 * m.bob - 10 * m.hop);
        rotate(p.pelican_leg_right, -6 * m.bob + 10 * m.hop);
        rotate(p.pelican_accents, 7 * m.echo);
        p.pelican_accents.node.setAttribute("opacity", ["idle", "wait", "done", "error"].includes(action) ? 0 : m.lift);
        scale(p.pelican_eyes, 1, m.blink);
      },
    },
    crab: {
      badge: [373, 743], zoom: .94, hopOffset: 11,
      pose(p, m) {
        const snip = Math.max(0, m.rhythm);
        rotate(p.crabClawL, 10 + 22 * m.lift + 9 * m.echo);
        rotate(p.crabClawR, -16 + 17 * m.lift + 6 * m.rhythm);
        rotate(p.scissors, 4 * m.echo);
        rotate(p.scissorBladeR, 6 * m.lift - 24 * snip);
        rotate(p.scissorBladeL, -5 * m.lift + 15 * snip);
        rotate(p.crabLegsL, 5 * m.echo - 10 * m.hop);
        rotate(p.crabLegsR, -5 * m.echo + 10 * m.hop);
        rotate(p.crabLegL1, 4 * m.bob + 8 * m.rhythm);
        rotate(p.crabLegL2, -5 * m.bob - 6 * m.rhythm);
        rotate(p.crabLegL3, 5 * m.bob + 5 * m.rhythm);
        rotate(p.crabLegR1, 4 * m.bob - 6 * m.rhythm);
        rotate(p.crabLegR2, -5 * m.bob + 7 * m.rhythm);
        rotate(p.crabLegR3, 6 * m.bob - 4 * m.rhythm);
        rotate(p.crabBody, m.look * .5, 0, 2 * m.worry);
        scale(p.crabEyes, 1, m.blink);
        scale(p.crabMouth, 1, .58 + .40 * m.lift);
      },
    },
    owl: {
      badge: [744, 686], zoom: .92,
      pose(p, m) {
        rotate(p.owlHead, -m.look, 0, 2 * m.worry);
        rotate(p.owlWing, 3 * m.lift + 9 * m.rhythm, 3 * m.echo, 16 * (1 - m.lift) - 5 * m.echo);
        rotate(p.glass, 13 * m.echo - 5 * m.worry);
        show(p.lensPupil, 1, `translate(${7 * m.echo} ${-5 * m.rhythm + 6 * m.worry})`);
        rotate(p.owlLeft, -8 * m.echo, -2 * m.rhythm, -10 * m.lift);
        rotate(p.owlFoot0, 9 * m.hop);
        rotate(p.owlFoot1, -9 * m.hop);
        rotate(p.beak, 9 * m.echo + 5 * m.worry);
      },
    },
    hedgehog: {
      badge: [345, 560], zoom: .96,
      pose(p, m, action) {
        rotate(p.hedgehog_head, m.look * .64);
        rotate(p.hedgehog_arm, 24 - 30 * m.lift + 13 * m.rhythm);
        rotate(p.hedgehog_comb, -19 * m.echo + 6 * m.lift);
        rotate(p.hedgehog_paper_left, -9 * m.rhythm, -3 * m.rhythm, 8 * m.echo);
        rotate(p.hedgehog_paper_top, 14 * m.echo, 2 * m.echo, -10 * m.rhythm);
        rotate(p.hedgehog_paper_front, -8 * m.echo, -2 * m.echo, 6 * m.rhythm);
        rotate(p.hedgehog_tail, 9 * m.bob - 8 * m.lift);
        rotate(p.hedgehog_spines_back, -3 * m.rhythm);
        rotate(p.hedgehog_spines_front, 3 * m.echo);
        rotate(p.hedgehog_ear_left, -5 * m.echo - 7 * m.worry);
        rotate(p.hedgehog_ear_right, 5 * m.rhythm + 7 * m.worry);
        rotate(p.hedgehog_foot_left, 8 * m.hop);
        rotate(p.hedgehog_foot_right, -8 * m.hop);
        p.hedgehog_accents.node.setAttribute("opacity", (.42 + .38 * m.lift) * m.workBlend);
        scale(p.hedgehog_eyes, 1, m.blink);
        scale(p.hedgehog_mouth, 1, .49 + .5 * m.lift);
      },
    },
    squirrel: {
      badge: [1029, 460], zoom: .98, hopOffset: 8,
      pose(p, m, action, t) {
        rotate(p.squirrelHead, m.look, 0, 3 * m.worry);
        const tail = p.squirrelTail;
        const tailAngle = 9 * m.bob + 9 * m.echo - 13 * m.worry;
        const tailLift = 9 * m.hop;
        rotate(tail, tailAngle, 0, tailLift);
        const [backX, backY] = turned(tail, -tailAngle, 1193, 686 - tailLift);
        const [neckX, neckY] = turned(tail, -tailAngle, 1191, 651 - tailLift);
        const outline = tail.node.firstElementChild;
        // 回接到身體內側，讓擺尾時尾根也留在背後。
        const tip = outline.getAttribute("d").split("1326 674")[0];
        outline.setAttribute("d", `${tip}1326 674C1294 702 ${backX + 40} ${backY + 19} ${backX} ${backY}
          L${neckX} ${neckY}C${neckX + 38} ${neckY + 5} 1244 675 1262 672Z`);
        rotate(p.squirrelHip, -4 * m.echo);
        rotate(p.squirrelFoot, -12 * m.hop + 6 * m.rhythm);
        rotate(p.squirrelEarL, -6 * m.echo - 7 * m.worry);
        rotate(p.squirrelEarR, 7 * m.rhythm + 6 * m.worry);
        const { node, x, y } = p.squirrelArm;
        const sorting = action === "work";
        const reach = sorting ? smooth(.06, .24, t) - smooth(.49, .75, t) : 0;
        const lower = smooth(17 / 36, 23 / 36, t);
        const armAngle = (5 + 16 * m.lift + 11 * m.rhythm) * (1 - reach) + (-27 + 37 * lower) * reach;
        const stretch = 1 + (.55 - .40 * reach) * m.lift + .60 * reach;
        node.setAttribute("transform",
          `translate(${x} ${y}) rotate(${armAngle}) scale(${stretch} 1) translate(${-x} ${-y})`);
        const wrist = -16 * m.echo + 7 * m.worry;
        rotate(p.squirrelHand, wrist);
        rotate(p.jar, (7 - 5 * m.workBlend) * m.echo, 4 * m.rhythm, -3 * m.hop);
        rotate(p.jarCap, -4 * m.rhythm);
        const paperVisible = sorting && t >= 8 / 36 && t < 25 / 36;
        const approach = smooth(17 / 36, 21 / 36, t);
        const center = smooth(20 / 36, 23 / 36, t);
        const drop = smooth(20 / 36, 24 / 36, t);
        show(p.jarPaper, paperVisible ? smooth(7 / 36, 10 / 36, t) : 0,
          `translate(${1330 - 45 * center} ${565 + 75 * approach + 170 * drop})
           rotate(${-8 + 16 * approach - 8 * drop}) scale(${1 - .23 * approach - .17 * drop})`);
        scale(p.squirrelEyes, 1, m.blink);
        scale(p.squirrelMouth, 1, .47 + .5 * m.lift);
      },
    },
    firefly: {
      badge: [1280, 88], zoom: .94,
      pose(p, m, action, t) {
        const flutter = action === "work" ? Math.sin(5 * TAU * t)
          : action === "idle" || action === "wait" ? .46 * Math.sin(3 * TAU * t) : 0;
        rotate(p["firefly-wing-upper"], -14 + 10 * m.rhythm + 15 * flutter);
        rotate(p["firefly-wing-lower"], 17 + 8 * m.echo + 14 * flutter);
        rotate(p["firefly-arm-left"], -28 + 18 * m.lift + 8 * m.rhythm);
        rotate(p["firefly-arm-right"], -14 * m.lift + 12 * m.echo);
        rotate(p["firefly-flag"], -3 + 10 * (1 - m.lift) + 4 * m.echo);
        rotate(p["firefly-head"], m.look, 0, 2 * m.worry);
        rotate(p["firefly-antenna-left"], 6 * m.rhythm - 10 * m.worry);
        rotate(p["firefly-antenna-right"], -6 * m.echo + 10 * m.worry);
        rotate(p["firefly-abdomen"], -7 * m.rhythm + 5 * m.worry);
        rotate(p["firefly-glow"], 4 * m.echo);
        p["firefly-glow"].node.setAttribute("opacity", .12 + .87 * m.lift);
        scale(p["firefly-eyes"], 1, m.blink);
        scale(p["firefly-mouth"], 1, .52 + .45 * m.lift);
      },
    },
  };

  globalThis.pose = function pose(svg, name, action, t) {
    t = Math.max(0, Math.min(1, t));
    if (name === "cat") {
      poseCat(svg, action, t);
      return;
    }
    const role = roles[name];
    if (!role) return;

    const { parts, effects, centerX, centerY, badgeScale } = roleParts(svg, name);
    const frame = motion(action, t);
    const root = parts[name];
    const flightX = name === "firefly" ? 14 * frame.bob + 8 * frame.rhythm : 0;
    const flightY = name === "firefly" ? -10 * frame.bob : 0;
    const y = frame.y + flightY + (role.hopOffset ?? 0) * frame.hop;
    root.node.setAttribute("transform", `translate(${flightX} ${y})
      rotate(${frame.lean} ${root.x} ${root.y})
      translate(${centerX} ${centerY}) scale(${role.zoom}) translate(${-centerX} ${-centerY})`);
    role.pose(parts, frame, action, t);
    if (parts.frown) {
      const mouth = parts[mouthIds[name]];
      const frown = action === "error" && t >= 1 / 35;
      mouth.node.setAttribute("opacity", frown ? 0 : 1);
      show(parts.frown, frown ? 1 : 0, `translate(${mouth.x} ${mouth.y}) scale(${name === "firefly" ? .64 : 1})`);
    }

    const [badgeX, badgeY] = role.badge;
    for (const [key, layer] of Object.entries(effects)) {
      const amount = key === action ? frame.mark : 0;
      show(layer, amount === 0 ? 0 : 1,
        `translate(${badgeX} ${badgeY}) scale(${badgeScale * (.36 + .64 * amount)})`);
    }
  };
})();
