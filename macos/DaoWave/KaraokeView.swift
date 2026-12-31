import SwiftUI

// Paint a prefix of actual Characters instead of clipping a rectangle across
// a line. This also works with proportional type, wrapped lyrics and emoji.
@MainActor
struct SingingText: View {
    let text: String
    let line: LyricDisplay
    @ObservedObject var timeline: Timeline
    let paused: Bool
    let speed: Double
    let delay: Double
    let accent: Color

    var body: some View {
        TimelineView(.animation(minimumInterval:1.0/24,paused:paused)) { _ in
            let now = timeline.estimate(paused:paused,speed:speed) - delay
            let index = WordBeat.prefix(in:text,beats:line.words,start:line.start,end:line.end,time:now)
            let split = text.index(text.startIndex,offsetBy:index)
            Text(verbatim:String(text[..<split])).foregroundColor(accent) +
                Text(verbatim:String(text[split...])).foregroundColor(.white.opacity(0.70))
        }
    }
}

@MainActor
struct RollingLyrics: View {
    @ObservedObject var player: Player
    let centered: Bool
    let highlight: Bool
    let accent: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var point: CGFloat {
        min(44,CGFloat(player.options.captionSize)*(player.musicFocus ? 1.52 : 1.04))
    }

    var body: some View {
        GeometryReader { geo in
            ScrollViewReader { proxy in
                ScrollView(.vertical,showsIndicators:false) {
                    LazyVStack(alignment:centered ? .center : .leading,spacing:player.musicFocus ? 24 : 14) {
                        ForEach(player.cues.indices,id:\.self) { i in
                            if player.cues.indices.contains(i) {
                                row(player.cues[i],index:i).id(i)
                            }
                        }
                    }.padding(.vertical,max(0,geo.size.height/2-point))
                }.onAppear { follow(proxy,animated:false) }
                    .onChange(of:player.lyric?.index) { _ in follow(proxy,animated:true) }
                    .onChange(of:geo.size) { _ in follow(proxy,animated:false) }
                    .onChange(of:player.cueRevision) { _ in follow(proxy,animated:false) }
                    .mask(LinearGradient(stops:[.init(color:.clear,location:0),.init(color:.black,location:0.15),
                        .init(color:.black,location:0.85),.init(color:.clear,location:1)],startPoint:.top,endPoint:.bottom))
            }
        }
    }

    private func follow(_ proxy:ScrollViewProxy,animated:Bool) {
        guard !player.cues.isEmpty else { return }
        let active = player.lyric?.index ?? player.cues.firstIndex { $0.start > player.timeline.position-player.captionDelay }
            ?? (player.cues.count-1)
        withAnimation(animated && !reduceMotion ? .easeInOut(duration:0.32) : nil) {
            proxy.scrollTo(active,anchor:.center)
        }
    }

    private func row(_ cue:Cue,index:Int) -> some View {
        let selected = player.lyric?.index == index
        return Button {
            player.control("seek",max(0,min(player.duration,cue.start+player.captionDelay)))
        } label: {
            VStack(alignment:centered ? .center : .leading,spacing:6) {
                Group {
                    if highlight, let line = player.lyric, line.index == index {
                        SingingText(text:cue.original,line:line,timeline:player.timeline,
                                    paused:player.paused || !player.stageVisible,speed:player.speed,
                                    delay:player.captionDelay,accent:accent)
                    } else {
                        Text(verbatim:cue.original).foregroundColor(.white.opacity(selected ? 1 : 0.44))
                    }
                }.font(.system(size:point,weight:.bold,design:.rounded)).lineLimit(4).minimumScaleFactor(0.68)
                if !cue.translation.isEmpty {
                    Text(verbatim:cue.translation).font(.system(size:point*0.72,weight:.medium))
                        .foregroundColor(.white.opacity(selected ? 0.94 : 0.46)).lineLimit(3)
                }
            }.multilineTextAlignment(centered ? .center : .leading)
                .frame(maxWidth:.infinity,alignment:centered ? .center : .leading)
                .padding(.vertical,4).contentShape(Rectangle())
        }.buttonStyle(.plain).help("跳到 " + clockText(cue.start))
    }
}
