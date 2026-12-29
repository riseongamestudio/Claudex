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
            ConversationBrand.Badge geometry=ConversationBrand.badgeGeometry(size,true);
            float radius=geometry.radius,glyph=geometry.glyph;
            double distance=Math.hypot(size/2f-geometry.x,size/2f-geometry.y);
            require(distance+radius<=size*(66f/108f)/2f+0.001f,"badge fits Android adaptive safe circle");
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
            float x=(geometry.x-inset)/content,y=(geometry.y-inset)/content,r=radius/content;
            require(Math.abs(x-.5f)<.0001f && y-r>=.05f && y+r<=.33f,"centered at top, clear of main artwork");
            for (float side : new float[] {.13f,.87f}) {
                require(Math.hypot(x-side,y-.87f)>r+.19f,"clear of left or right system app badge");
                require(Math.hypot(x-side,y-.13f)>r+.14f,"clear of left or right unread dot");
            }
            require(r>=.125f && r<=.135f && Math.sqrt(2f)*glyph<=radius,"provider remains legible");
            ConversationBrand.Badge notification=ConversationBrand.badgeGeometry(size,false);
            require(Math.abs(notification.x/size-38f/192f)<.00001f && notification.x==notification.y
                    && Math.abs(notification.radius/size-24f/192f)<.00001f
                    && Math.abs(notification.glyph/size-15f/192f)<.00001f,"regular notification badge unchanged");
            float[] regular=ConversationBrand.contentGeometry(size,false);
            require(regular[0]==0f && regular[1]==size,"ordinary notification photograph remains full bleed");
        }
        System.out.println("Conversation owner, adaptive viewport landmarks and badge geometry: PASS");
    }
}
