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
        for (String kind : new String[] {"Claude","Claude CLI"}) require("claude".equals(ConversationBrand.fromKind(kind)),"exact Claude transport");
        for (String kind : new String[] {"Desktop","CLI","Agent"}) require("codex".equals(ConversationBrand.fromKind(kind)),"exact Codex transport");
        for (String kind : new String[] {null,"","Claude Lead","Claude proxy","codex","Agents","List"})
            require("".equals(ConversationBrand.fromKind(kind)),"unknown kind never becomes a provider");
        for (String value : new String[] {null,"","unknown","Claude"})
        {
            require(!ConversationBrand.rememberKnown(null,null,null,value),"partial owner miss never accesses or clears the authoritative cache");
            require(!ConversationBrand.rememberRendered(null,null,null,value),"cold JNI miss never accesses or clears the authoritative cache");
        }
        for (float size : new float[] {48f,72f,108f,192f,288f,432f}) {
            float[] geometry=ConversationBrand.badgeGeometry(size);
            float center=geometry[0],radius=geometry[1],glyph=geometry[2];
            float distance=(float)Math.hypot(size/2f-center,size/2f-center);
            require(distance+radius<=size*(66f/108f)/2f+0.001f,"badge fits Android adaptive safe circle");
            require(center+radius<=size/2f,"badge does not enter Android bottom-right app badge area");
            require(center-radius>0f && glyph>0f && glyph<radius,"badge and glyph remain inside the bitmap");
            float[] viewport=ConversationBrand.contentGeometry(size,true);
            float inset=viewport[0],content=viewport[1];
            require(Math.abs(content/size-2f/3f)<0.00001f,"adaptive photograph occupies the central 72/108 viewport");
            require(Math.abs(inset*2f+content-size)<0.001f,"adaptive viewport stays centered");
            // The system expands this viewport to the visible icon. Landmarks
            // must retain their normalized positions, rather than zoom 1.5x.
            for (float landmark : new float[] {0f,.1f,.25f,.5f,.75f,.9f,1f}) {
                float bitmapPosition=inset+landmark*content;
                float shown=((bitmapPosition-size/2f)*1.5f+size/2f)/size;
                require(Math.abs(shown-landmark)<0.00001f,"adaptive source landmark scale is 1:1 after the system transform");
            }
            float shownCenter=(center-inset)/content,shownRadius=radius/content;
            require(shownCenter>=.26f && shownCenter<=.28f,"provider badge is aligned near the lower-left rim");
            require(shownRadius>=.125f && shownRadius<=.135f,"provider badge remains readable without covering the avatar");
            require(shownCenter+shownRadius<=.41f,"provider badge leaves the central avatar content clear");
            require(Math.sqrt(2f)*glyph<=radius,"provider vector corners fit the badge disk");
            float[] notification=ConversationBrand.badgeGeometry(size,false);
            require(notification[0]-notification[1]>0f,"notification badge stays inside the full square");
            require(notification[0]+notification[1]<size/2f,"notification badge avoids the bottom-right app mark");
            require(notification[2]>0f && notification[2]<notification[1],"notification glyph fits its badge");
            require(notification[0]<geometry[0],"ordinary bitmap does not inherit adaptive safe-zone inset");
            require(Math.abs(notification[0]/size-38f/192f)<0.00001f && Math.abs(notification[1]/size-24f/192f)<0.00001f,
                    "regular notification badge geometry stays unchanged");
            float[] regular=ConversationBrand.contentGeometry(size,false);
            require(regular[0]==0f && regular[1]==size,"ordinary notification photograph remains full bleed");
        }
        System.out.println("Conversation owner, adaptive viewport landmarks and badge geometry: PASS");
    }
}
