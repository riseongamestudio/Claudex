package com.riseon.cockdex;

/** Pure contract/geometry test. No Android runtime, pairing or device access. */
public final class ConversationBrandTest {
    private static void require(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }
    public static void main(String[] args) {
        require("claude".equals(ConversationBrand.valid("claude")), "exact Claude owner");
        require("codex".equals(ConversationBrand.valid("codex")), "exact Codex owner");
        for (String value : new String[] {null,"","Claude","CODEX","Desktop","Agent","Claude Lead","codex project"," claude"})
            require("".equals(ConversationBrand.valid(value)), "do not guess provider from a title/type");
        for (float size : new float[] {108f,192f,288f,432f}) {
            float[] geometry=ConversationBrand.badgeGeometry(size);
            float center=geometry[0],radius=geometry[1],glyph=geometry[2];
            float distance=(float)Math.hypot(size/2f-center,size/2f-center);
            require(distance+radius<=size*(66f/108f)/2f+0.001f,"badge fits Android adaptive safe circle");
            require(center+radius<=size/2f,"badge does not enter Android bottom-right app badge area");
            require(center-radius>0f && glyph>0f && glyph<radius,"badge and glyph remain inside the bitmap");
            float[] notification=ConversationBrand.badgeGeometry(size,false);
            require(notification[0]-notification[1]>0f,"notification badge stays inside the full square");
            require(notification[0]+notification[1]<size/2f,"notification badge avoids the bottom-right app mark");
            require(notification[2]>0f && notification[2]<notification[1],"notification glyph fits its badge");
            require(notification[0]<geometry[0],"ordinary bitmap does not inherit adaptive safe-zone inset");
        }
        System.out.println("Conversation owner and adaptive badge geometry: PASS");
    }
}
