/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, expect, test, vi } from "vitest";
import { assistantSession, readHistoryPolicy } from "../src/assistant-session.js";
import { createCanvasStage } from "../src/canvas/canvas-stage.js";
import { assistantViews } from "../src/surface-host.js";
import { disposeSurfaceTree } from "../src/surface.js";
import { isSurface } from "../src/surface-wire.js";
import { clearProtectedTabState } from "../../../web/static/src/client/session-boundary.js";

const catalogId = "urn:erpforall:assistant:1";
const history = {turns:6, bytes:131072, message_bytes:4096, saved_sessions:true, ui_catalog:catalogId};
const ui = (surfaceId:string, text:string) => ({version:"1.0",createSurface:{
  surfaceId, catalogId, sendDataModel:false,
  components:[{id:"root",component:"Text",text}], dataModel:{title:"Overview",panels:[],data:[],prefill:{},artifacts:[]},
}});

afterEach(() => {
  disposeSurfaceTree(document.body);
  document.body.replaceChildren();
  clearProtectedTabState();
});

test("a negotiated turn and revision share one live answer in chat and Canvas", async () => {
  let count = 0;
  const request = vi.fn<typeof fetch>().mockImplementation(async (_url, init) => {
    const {request_id} = JSON.parse(String(init!.body));
    count++;
    return Response.json({session_id:17,text:"View ready",ui:ui(request_id, "Part " + count),ui_revise:count > 1});
  });
  const chat = assistantSession({}, 7, "test", {userId:51, request, history:readHistoryPolicy(history)});
  const views = assistantViews({},chat,7,"test");
  await chat.send("Give me a plan");
  const sent = JSON.parse(String(request.mock.calls[0]![1]!.body));
  expect(sent).toMatchObject({ui_catalog:catalogId,ui_components:[],company_id:7});
  const answer = chat.messages.at(-1)?.canvas;
  if (!isSurface(answer)) throw new Error("Missing negotiated surface");
  expect(answer.surfaceId).toBe(sent.request_id);
  const inline = views.inChat(answer), stage = createCanvasStage(undefined,undefined,undefined,undefined,views.mount);
  document.body.append(inline,stage.node);
  stage.renderArtifact(answer);
  expect(inline.textContent).toContain("Part 1");
  expect(stage.node.textContent).toContain("Part 1");
  await chat.send("Revise the plan");
  expect(chat.messages.at(-1)?.canvas).toBe(answer);
  expect(views.inChat(answer)).toBe(inline);
  expect(inline.textContent).toContain("Part 2");
  expect(stage.node.textContent).toContain("Part 2");
  expect(stage.node.querySelectorAll(".ai-surface")).toHaveLength(1);
  expect(stage.node.querySelectorAll(".ai-surface-toolbar .canvas-card-btn-close")).toHaveLength(1);
  expect(inline.querySelector(".canvas-card-btn-close")).toBeNull();
  expect(isSurface(JSON.parse(JSON.stringify(answer)))).toBe(false);
  expect(stage.detectAndRender("```json\n"+ JSON.stringify(answer)+"\n```")).toBe(false);
  expect(window.sessionStorage.getItem("erp.session.ai.51.7.messages")).toBe("[]");
  stage.dispose();
  clearProtectedTabState();
  expect(chat.conversationId).toBeUndefined();
});

test.each([catalogId, "other"])("wrong request or unknown catalog %s preserves the safe answer only", async advertised => {
  const request = vi.fn<typeof fetch>().mockResolvedValue(Response.json({
    session_id:12,text:"Summary",ui:ui("wrong-request", "hidden"),ui_revise:false,
    operations:[{name:"Read",model:"sale.order",status:"completed",ids:[]}],
  }));
  const chat = assistantSession({}, 7, "test", {userId:51,request,
    history:readHistoryPolicy({...history,ui_catalog:advertised})});
  await chat.send("Report");
  const sent = JSON.parse(String(request.mock.calls[0]![1]!.body));
  expect(sent.ui_catalog).toBe(advertised === catalogId ? catalogId : undefined);
  const reply = chat.messages.at(-1)!;
  expect(reply.canvas).toBeUndefined();
  expect(reply.text).toContain("Summary");
  expect(reply.text).toContain("unavailable");
  expect(reply.operations?.[0]?.status).toBe("completed");
});

test("a document review returned by resume keeps its own ID, even when no review link is visible", async () => {
  const pending = {name:"Confirm",model:"sale.order",ids:[1],status:"awaiting_approval",approval_request_id:12};
  const after = {name:pending.name,model:pending.model,ids:[1],status:"document_pending"};
  const request = vi.fn<typeof fetch>()
    .mockResolvedValueOnce(Response.json({text:"Review",session_id:17,operations:[pending]}))
    .mockResolvedValueOnce(Response.json({...after,approval_request_id:31}))
    .mockResolvedValueOnce(Response.json(after));
  const chat = assistantSession({}, 7, "test", {userId:51,request,history:readHistoryPolicy(history)});
  await chat.send("Confirm");
  await chat.resumeOperation(12);
  expect(chat.messages.at(-1)?.operations?.[0]?.approval_request_id).toBe(31);
  expect((await chat.resumeOperation(12)).approval_request_id).toBeUndefined();
});
