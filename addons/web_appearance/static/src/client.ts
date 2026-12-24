/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { registerFieldWidget, registerThemeChoice } from "@erpforall/client";
import { chooseAppearance } from "./appearance.js";
import { themeChoiceWidget } from "./theme-choice.js";

registerThemeChoice(environment => chooseAppearance(environment, window.localStorage));
registerFieldWidget("web_appearance.theme_choice", { kinds: ["char"], render: themeChoiceWidget });
