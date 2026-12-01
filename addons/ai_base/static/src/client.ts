/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { registerClientAction, registerCommandProvider, registerFieldWidget, registerSystrayItem } from "@erpforall/client";
import { savedInsight } from "./saved-insight.js";
import { capabilities } from "./capabilities.js";
import { workspace } from "./workspace.js";
import { modelList, providerModel } from "./model-list.js";
import { assistantChat, assistantCommands } from "./assistant-chat.js";

registerCommandProvider("ai_base.assistant", { provide: assistantCommands });
registerSystrayItem("ai_base.assistant", { render: assistantChat });
registerFieldWidget("ai_base.provider_model", { kinds: ["char"], render: providerModel });
registerFieldWidget("ai_base.model_list", { kinds: ["text"], render: modelList });

registerClientAction("ai_base.workspace", { create: workspace });

registerClientAction("ai_base.saved_insight", { create: savedInsight });

registerClientAction("ai_base.tools", { create: env => capabilities(env, "tool") });
registerClientAction("ai_base.skills", { create: env => capabilities(env, "skill") });
