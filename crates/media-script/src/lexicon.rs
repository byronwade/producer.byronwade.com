//! Everyday words that usually mean a production needs something. A "?" marks words that are often
//! verbs or have another meaning, which only count after "a", "the", "her" and the like.
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

const PROPS: &str = "ashtray,axe,backpack,badge,bag,ball,balloon,bandage,banknote,basket,bat?,baton,battery,binoculars,blanket,blowtorch,blueprint,board?,book?,\
bottle,bouquet,bowl,box?,bracelet?,bread,briefcase,broom,brush?,bucket,bullet,business card,cable,cactus,cage,cake,calculator,calendar,camcorder,camera,can?,candle,\
candlestick,cane,canister,card?,cardboard box,cash,cassette,chain?,chair,chainsaw,chalk,chalice,champagne,chart?,check?,chess board,chessboard,chest?,chisel,chocolate,\
chopsticks,cigar,cigarette,clamp?,clipboard,clock,cocktail,coffee,coffee cup,coffin,coin,compass,computer,confetti,cookie,cooler?,corkscrew,crate,credit card,cross?,\
crossbow,crowbar,crown?,crutch,crystal ball,cup,cushion,dagger,desk,detonator,diary,dice,dish?,document,doll,donut,dough,drawing?,drill?,drink?,drone,duct tape,dumbbell,\
dynamite,earphones,easel,egg,envelope,evidence bag,extension cord,fan?,file?,film reel,fire extinguisher,first aid kit,fishing rod,flag,flare?,flash drive,flashlight,flask,flour,\
flower,flute,folder,food,football,fork,form?,frame?,fruit,frying pan,game controller,gavel,gift,glass?,glue,goblet,grenade,grocery bag,groceries,guitar,gun,hairbrush,hammer?,\
hamburger,handbag,handcuffs,handkerchief,hard drive,headset,holster,hook?,hose?,hourglass,id card,invoice,iron?,jar,jewel,journal,jug,kettle,key,keyboard,keys,kite,knife,\
ladder,lamp,lantern,laptop,leash,ledger,lens,letter,lighter,light bulb,lipstick,loaf,lock?,locket,luggage,lunchbox,machete,machine gun,magazine,magnet,magnifying glass,\
manuscript,map?,mask?,match?,matches?,matchbox,meal,medal,medicine,megaphone,menu,microphone,microscope,milk,mirror?,money,monitor?,mop?,mug,musket,nail?,napkin,necklace?,\
needle,newspaper,note?,notebook,notepad,oar,onion,package?,paddle?,padlock,page?,paint?,paintbrush,painting?,pan?,paper,paper bag,parasol,parcel,passport,pearl,pen?,pencil,pepper,\
photo,photograph?,piano,picnic basket,picture?,pie,pill,pillow,pipe?,pistol,pitcher,pizza,plank,plant?,plate,playing cards,pliers,polaroid,poster,pot?,potion,projector,purse,\
puzzle,radio?,razor,receipt,record player,recorder,remote,remote control,revolver,rifle,ring light,rock?,rope,rose?,ruler,saddle?,safe?,sandwich,satchel,saw?,scalpel,\
scissors,screwdriver,scroll?,shield?,shopping bag,shotgun,shovel?,sign?,skateboard,skull,sledgehammer,sleeping bag,smartphone,snack,soap,soda,spanner,spatula,spear,\
spoon,spray can,stapler,statue,stethoscope,stone?,stool,stretcher,suitcase,surfboard,sword,syringe,table?,tablecloth,tablet,tape?,tape measure,tea,teacup,teapot,teddy bear,\
telephone,telescope,television,tennis racket,tent,thermos,ticket,tin?,tissue,toast?,toolbox,toothbrush,torch?,towel?,toy,tray,tripod,trophy,trunk?,trumpet,tweezers,\
typewriter,umbrella,urn,usb stick,vase,vial,violin,walkie-talkie,wallet,wand,watering can,webcam,wheelchair,whip?,whiskey,whiteboard,whistle?,wine,wine glass,wooden spoon,\
wrench,phone,cell phone,mobile phone,sofa,couch,mattress,curtain,rug,shelf,ladle,apple,banana,orange?,carrot,lemon,tomato,potato,cheese,butter,rice,noodles,soup,salad,\
chili,chili pepper,candy,ice cream,popcorn,beer,vodka,rum,juice,tool,sandpaper,screw?,bolt?,glove box,crayon,marker?,sketch?,sketchbook,storyboard,tarot card,lottery ticket,\
birthday cake,gift box,jewelry box,music box,snow globe,treasure chest,gas mask,oxygen tank,test tube,beaker,specimen,sample?,petri dish,bible,contract?,will?,warrant,\
fingerprint,evidence,body bag,noose,shackles,lever,control panel,joystick,soldering iron,spray bottle,sponge,vacuum cleaner,hairdryer,clothes hanger,sewing machine,suit bag,\
abacus,accordion,air freshener,alarm clock,album,anchor,antenna,anvil,aquarium,armchair,arrow,atlas,avocado,baguette,bagpipes,banjo,banner,barbecue,barbell,barrel,\
basin,bassinet,bathtub,beanbag,bed,bedsheet,beer keg,beet,beetroot,bench,berries,bib,bin,binder,birdcage,biscuit,blender,blinds,blowdryer,body armor,bookcase,\
bookshelf,boombox,boomerang,bottle cap,bottle opener,bowling ball,bulb,bubble wrap,bulletin board,bun,bunk,bunting,burger,burrito,cabbage,cabinet,camera bag,canape,\
canvas,car seat,carton,case?,cauldron,cauliflower,cello,cereal,chandelier,charger,checkbook,cheroot,chewing gum,chips,chocolate bar,chopping board,christmas tree,\
clay,cleaver,clothesline,clothespin,coaster,coat rack,cobblestone,coconut,coffee machine,coffee maker,coffee table,colander,comb?,comic,comic book,compact mirror,\
confetti popper,console?,cooker,cot,cotton ball,counterfeit note,crackers,cradle,crash cart,crib,crisps,croissant,crockery,crystal,cuckoo clock,cue card,cupboard,\
cupcake,cutlery,cutting board,dart,dartboard,deck chair,deckchair,defibrillator,dishcloth,dishwasher,doormat,doorstop,drawer,dresser,drum,drumstick,dumpling,dumpster,\
dustpan,duster cloth,eraser,espresso machine,extension lead,feather,feather duster,fern,fire hose,firewood,fishbowl,fishing net,flowerpot,flyer,foil,foosball table,\
fountain pen,freezer,french fries,fries,fridge,frisbee,fuse box,garbage bag,garden gnome,garland,garlic,gem,generator,gimbal,gin,glitter glue,globe,golf ball,\
golf club,gramophone,grape,greeting card,grill?,gurney,hacksaw,ham,hammock,hamper,hand grenade,hand truck,harmonica,harp,harpoon,hatchet,hay bale,headstone,heater,\
helium tank,herb,highlighter,hoe,honey,hot dog,hourglass timer,hula hoop,ice,ice bucket,ice cube,incense,ink,inkwell,inhaler,iv bag,iv drip,iv line,iv stand,\
jack-in-the-box,jam,javelin,jerrycan,jukebox,kebab,kennel,kettlebell,keyring,keycard,key card,knitting,knitting needle,lampshade,lanyard,laptop bag,lasso,laundry,\
laundry basket,lawn chair,lawnmower,lei,lid,light switch,loom,loudspeaker,lollipop,loupe,macaron,mailbox,mallet,mandolin,mannequin,marble,marshmallow,matchstick,\
meatball,medal ribbon,melon,metal detector,metronome,microwave,mixing bowl,mousetrap,muffin,mushroom,music stand,nacho,napkin ring,neon sign,net?,nightstand,\
notice board,noticeboard,nut,oatmeal,omelette,organ?,origami,ornament,oven,overnight bag,pacifier,packet,paddleboard,padded envelope,palette,pallet,pancake,parchment,\
parking ticket,pasta,pastry,peach,peanut,pear,peas,pebble,pepper grinder,perfume,petition,phone book,phone charger,photo album,pickaxe,pickle,piggy bank,pincushion,\
pineapple,ping pong ball,pinwheel,pitchfork,placard,plaster cast,plinth,plunger,pocket knife,pocket watch,podium,poker,poker chip,police tape,pool cue,porridge,\
pot plant,potted plant,poster board,power bank,power cable,prawn,pram,prescription,pretzel,printer,prosthetic,pulse oximeter,pumpkin,puppet,purse strap,quill,quilt,\
rack,racket,radiator,radish,raft oar,rag,rake?,ramp,rattle toy,reading glasses,refrigerator,remote controller,ribbon,ring binder,rocking chair,rolling pin,rosary,\
rotary phone,rubber band,rubber duck,rubiks cube,rucksack,safety pin,salt,salt shaker,sandbag,sauce,saucepan,saucer,sausage,sawhorse,saxophone,scale model,scales,\
scarecrow,scepter,schoolbag,scone,scoreboard,sculpture,seashell,seat belt,seed packet,selfie stick,serving tray,sewing kit,shaving cream,shopping basket,\
shopping cart,shopping list,shopping trolley,shower curtain,shrimp,sieve,silver tray,sink,ski,ski pole,skewer,sleigh bell,slingshot,smoke detector,snooker cue,\
snowball,snowman,snow shovel,soap bar,soft toy,soil,souvenir,soy sauce,spade,spaghetti,sparkler,speaker,speech bubble,spice jar,spindle,spinning wheel,spreadsheet,\
squash racket,staff?,stake?,stamp?,staple gun,steak,stepladder,stereo,sticker,sticky note,stopwatch,stove,straw,streamer,string,stroller,strawberry,stuffed animal,\
sugar,sun hat rack,sunscreen,sushi,swab,swimming goggles,swing set,switchblade,synthesizer,syrup,taco,tambourine,tangerine,tapestry,tarp,tarpaulin,taser,tea towel,\
teabag,teaspoon,telegram,tennis ball,test paper,thermometer,thread,thumbtack,tiki torch,timer,tin opener,tinsel,tire iron,tissue box,toaster,toilet paper,toilet roll,\
tomahawk,tongs,tongue depressor,toothpaste,toothpick,torch battery,totem,tourniquet,toy car,toy train,traffic cone,trampoline,trap?,trash bag,trash can,travel mug,\
treadmill,treasure,treasure map,triangle?,trombone,trowel,tuba,tupperware,turntable,tv,twig,twine,ukulele,vacuum,vending machine,vinyl,vinyl record,violin case,\
vitamins,voice recorder,waffle,walking frame,walking stick,wardrobe,washing machine,water bottle,water jug,water pistol,watermelon,wax,wedding cake,weed whacker,\
wheel?,wheelbarrow,wicker basket,wind chime,windsock,wire,wok,wood,workbench,wreath,yarn,yo-yo,yoga mat,yogurt,zip tie,zipper bag";
const VEHICLES: &str = "aircraft,airplane,airship,ambulance,atv,bicycle,bike,biplane,boat,buggy,bulldozer,bus,cab,camper van,canoe,car,caravan,cargo ship,carriage,cart?,\
chariot,coach?,convertible,crane?,cruiser?,delivery van,digger,dinghy,ferry?,fire engine,fire truck,forklift,freight train,go-kart,golf cart,hearse,helicopter,hovercraft,jeep,\
jet,jet ski,kayak,limo,limousine,locomotive,lorry,minibus,minivan,moped,motorbike,motorboat,motorcycle,pickup,pickup truck,plane?,police car,quad bike,raft,rowboat,rowing boat,\
rickshaw,rocket,rv,sailboat,school bus,scooter,sedan,shuttle?,sled,sleigh,snowmobile,spacecraft,spaceship,speedboat,sports car,squad car,stagecoach,starship,station wagon,\
steamboat,submarine,subway car,suv,tank?,taxi,taxicab,tow truck,tractor,train?,tram,tricycle,truck?,trolley,tuk-tuk,van,wagon,warship,yacht,zeppelin,\
baby carriage,ballista,barge,battleship,blimp,bobsled,cable car,cement mixer,combine harvester,cruise ship,dirt bike,double-decker,double-decker bus,dump truck,\
estate car,fishing boat,flatbed,food truck,garbage truck,gondola,gyrocopter,hang glider,hatchback,horse box,hot air balloon,ice cream truck,ice cream van,mail truck,\
mobility scooter,motorhome,moving van,paddle boat,patrol boat,patrol car,pedalo,police cruiser,police van,racing car,roadster,rocketship,rover,segway,semi truck,\
semi-truck,space shuttle,spacecraft pod,sports utility vehicle,street sweeper,trailer,trawler,troop carrier,tugboat,unicycle,wreck?,ute,hay cart";
const WARDROBE: &str = "apron,armor,armour,backless dress,bandana,baseball cap,bathrobe,belt?,bikini,blazer,blouse,boots,bow tie,bowtie,bra,bridesmaid dress,camisole,cap?,\
cape?,cardigan,cloak?,clothes,coat?,corset,costume,cowboy hat,crown jewels,dress?,dressing gown,earring,evening gown,eyepatch,eye patch,fedora,flannel shirt,flight suit,\
gloves,glove,goggles,gown,hard hat,hat,headband,heels,helmet,high heels,hoodie,hospital gown,jacket,jeans,jersey,jumpsuit,kilt,kimono,lab coat,leather jacket,leggings,\
life jacket,lingerie,loafers,mittens,nightgown,overalls,overcoat,pajamas,pants,poncho,prom dress,pyjamas,raincoat,robe,sandals,sari,scarf,scrubs,shawl,shirt,shoes,\
shoe,shorts?,skirt,slippers,sneakers,socks,spacesuit,space suit,spectacles,stockings,suit?,sunglasses,glasses,suspenders,sweater,sweatshirt,sweatpants,swimsuit,\
t-shirt,tank top,tiara,tie?,tights,top hat,tracksuit,trench coat,trousers,turban,tutu,tuxedo,underwear,uniform,veil?,vest,waistcoat,wedding dress,wedding gown,wetsuit,\
wig,wings,duster,ear defenders,ear protectors,safety glasses,safety goggles,hazmat suit,bulletproof vest,name tag,wedding ring,engagement ring,wristwatch,watch?,\
ankle boots,anorak,ascot,aviators,balaclava,ballgown,ball gown,beanie,beret,biker jacket,birthday suit hat,blindfold,boa,bobble hat,boiler suit,bomber jacket,bonnet,\
boots spurs,bowler hat,boxer shorts,boxers,brooch,bucket hat,burqa,bustier,cargo pants,catsuit,chainmail,chef's hat,chef's whites,choker,clogs,cocktail dress,cowl,\
cravat,crop top,cufflinks,cummerbund,denim jacket,dinner jacket,dungarees,ear muffs,earmuffs,earpiece,epaulettes,face mask,face paint,fanny pack,fatigues,fez,\
flat cap,flip-flops,flip flops,football shirt,frock,fur coat,gas mask suit,gauntlet,habit?,halo,hairnet,hair clip,headdress,headscarf,hi-vis,high-vis vest,hijab,\
house coat,jewellery,jewelry,kaftan,khakis,kippah,knee pads,lederhosen,leotard,lifejacket,loincloth,long johns,mac?,mackintosh,mascot costume,moccasins,monocle,\
morning suit,nightdress,nightshirt,oilskin,onesie,overshirt,oven gloves,oven mitt,parka,peacoat,petticoat,pinafore,plaid shirt,platform shoes,polo shirt,pullover,\
pumps?,pyjama,pajama,raincoat hood,riding boots,rubber boots,rubber gloves,sailor suit,sash,shades,shackle bracelet,shin pads,shoelace,ski mask,slacks,slipper,\
sombrero,sports bra,stetson,stiletto,sunhat,surgical gloves,surgical mask,swim cap,swimming trunks,tabard,tee,trainers,trench,trilby,tunic,vestments,visor,waders,\
wellies,wellington boots,windbreaker,wristband,yarmulke,bowtie clip,tattoo";
const EFFECTS: &str = "avalanche,blizzard,blood,bloodstain,broken glass,bubbles,bullet hole,cloud of smoke,confetti cannon,debris,downpour,drizzle,dust?,dust cloud,earthquake,\
embers,explosion,fire?,fireball,fireworks,flame,flames,flood?,fog,foam?,force field,forcefield,ghost,gunfire,hail?,haze,hologram,hurricane,laser,laser beam,lava,lightning,\
magic,mist,monster,mushroom cloud,muzzle flash,portal,rain?,rainstorm,sandstorm,sawdust,slime,smoke?,snow?,snowstorm,spark,sparks,squib,steam?,storm?,sunbeam,tornado,\
wind?,wound?,scar?,bruise?,green screen,slow motion,slow-motion,time lapse,time-lapse,timelapse,freeze frame,split screen,lower third,lower-third,on-screen text,\
on screen text,title card,end card,b-roll,b roll,picture-in-picture,screen recording,superimpose,subtitle,vfx,animation,caption?,overlay?,jump cut,stop motion,stop-motion,\
asteroid,meteor,dragon,zombie,alien,robot arm,water?,wave?,waterfall,searchlight,spotlight,strobe light,strobe,puddle,spray?,pyrotechnics,fake blood,\
acid,aurora,avalanche debris,beam of light,black smoke,blue light,bolt of lightning,brine,cobweb,cracked screen,crossfade,dew,dry ice,dust mote,emergency lights,\
ember,fairy dust,fake snow,flashback effect,flickering lights,frost,gash,glitch,glitter,goo,gore,gunshot wound,heat haze,icicle,impact crater,ink cloud,lens flare,\
lightning bolt,mud?,neon glow,oil slick,police lights,poison gas,pop-up text,rainbow,rubble,sea spray,shockwave,shooting star,snowfall,soap bubbles,soot,spell?,\
sweat?,swarm,text on screen,text overlay,teleporter,tentacle,time lapse sequence,tremor,vapor,vortex,whirlpool,wire work,x-ray,zoom effect,snowflake,sunlight?,\
moonlight,shadow puppet,countdown,progress bar,meme,emoji,screenshot,screen capture";
const ANIMALS: &str = "ant,ape,bat colony,bear?,bee,bird,buffalo,bull,butterfly,camel,cat,cattle,chicken,cobra,cow,coyote,crab,crocodile,crow,deer,dog,dolphin,donkey,dove?,duck?,\
eagle,elephant,falcon,fish?,flies?,fox,frog,goat,goldfish,goose,gorilla,hamster,hawk,hen,horse,hound,insect,jellyfish,kitten,lamb,leopard,lion,lizard,monkey,moth,mouse?,mule,\
octopus,owl,ox,oxen,panther,parrot,penguin,pig,pigeon,pony,puppy,rabbit,raccoon,rat,raven,rooster,scorpion,seagull,shark,sheep,snake?,spider,squirrel,swan,tiger,toad,\
tortoise,turtle,vulture,whale,wolf,zebra,\
alligator,alpaca,anteater,antelope,armadillo,badger,barracuda,beagle,beaver,beetle,bison,boar,budgie,bulldog,bullfrog,calf?,canary,caterpillar,centipede,chameleon,\
cheetah,chick,chimpanzee,chipmunk,clam,cockatoo,cockroach,cricket,crane bird,cub,dachshund,dalmatian,dinosaur,dragonfly,eel,elk,emu,ferret,firefly,flamingo,flea,\
gazelle,gecko,gerbil,giraffe,grasshopper,guinea pig,hedgehog,heron,hippo,hummingbird,hyena,iguana,jackal,jaguar,jellyfish swarm,kangaroo,koala,kingfisher,ladybug,\
ladybird,lemur,llama,lobster,magpie,meerkat,mole?,mongoose,moose,mosquito,newt,ostrich,otter,peacock,pelican,pheasant,piglet,piranha,poodle,porcupine,possum,python,\
quail?,ram?,reindeer,rhino,rhinoceros,robin,rottweiler,salamander,salmon,sea lion,seahorse,sheepdog,shrew,skunk,sloth,slug,snail,sparrow,spaniel,squid,starfish,stork,\
swallow?,tadpole,tarantula,terrier,termite,trout,tuna,turkey,walrus,wasp,weasel,wildebeest,wolverine,wombat,woodpecker,worm,yak";
const EXTRAS: &str = "accountant,agent,ambassador,artist,assistant,astronaut,athlete,audience,babysitter,bailiff,ballerina,bandit,banker,barber,barista,barman,bartender,beggar,bellhop,\
bodyguard,boxer,boy,bride,bridesmaid,busker,butcher,butler,buyer,bystander,captain,cashier,chauffeur,cheerleader,chef,child,children,choir,cleaner,clerk,clown,commuter,congregation,\
contestant,cop,courier,cowboy,crew,criminal,crowd?,customer,cyclist,dancer,deputy,detective,diner,diver,doctor,doorman,driver,dealer,elder,employee,engineer,executive,fan club,\
farmer,firefighter,fireman,fisherman,flight attendant,gangster,gardener,girl,groom?,guard?,guest,gunman,henchman,hiker,host?,hostage,hunter,inmate,janitor,jogger,journalist,\
judge?,juror,jury,kid?,king,knight,lawyer,librarian,lifeguard,maid,mailman,man?,men,mechanic,merchant,miner,mob?,model?,monk,mother,mourner,musician,neighbor,neighbour,ninja,nun,\
nurse?,officer,old man,old woman,onlooker,orderly,paramedic,partygoer,passenger,passerby,passersby,pedestrian,photographer,pilot?,pirate,plumber,police,police officer,policeman,\
policewoman,porter,postman,presenter,priest,prisoner,protester,queen,receptionist,referee,reporter,rider,robber,sailor,salesman,scientist,secretary,security guard,server,shopkeeper,\
shopper,singer,skater,soldier,spectator,student,surgeon,surfer,swat team,tailor,teacher,teenager,thief,thug,tourist,trooper,usher?,vendor,veteran,villager,visitor,waiter,\
waitress,warrior,witch,witness?,wizard,woman,women,worker,wrestler,youth,zookeeper,\
acrobat,actor,actress,archer,archaeologist,architect,auctioneer,baby,baker,band member,barmaid,blacksmith,bouncer,bricklayer,bridesmaid group,builder,bus driver,\
cadet,camera operator,cameraman,caretaker,carpenter,choirboy,civilian,coach driver,colleague,concierge,conductor,construction worker,convict,croupier,cultist,curator,\
customs officer,dj,dog walker,electrician,extra,fishmonger,florist,foreman,fortune teller,gambler,goalkeeper,graduate,grocer,guitarist,handyman,herald?,hippie,\
homeless man,hostess,hotel guest,housekeeper,infant,instructor,intern,interpreter,investor,jester,jockey,juggler,lab technician,landlady,landlord,lawnmower man,\
lumberjack,magician,marine,matador,medic,milkman,moderator,mountaineer,mugger,news crew,newsreader,office worker,operator,painter,party guest,peasant,pharmacist,\
pianist,pickpocket,picnicker,pilgrim,policemen,politician,professor,pupil,ranger,recruit?,refugee,roadie,roommate,schoolboy,schoolchildren,schoolgirl,sentry,servant,\
sheriff,skateboarder,skier,sniper,spy?,stagehand,staff member,stranger,streamer friend,street performer,street vendor,stuntman,sunbather,swimmer,taxi driver,\
technician,teller,toddler,traffic warden,trainer?,truck driver,twins,valet,violinist,volunteer,warden,watchman,welder,zombie extra";
/// Things you hear, named.
const SOUNDS: &str = "alarm,applause,bell,birdsong,chatter?,doorbell,drumbeat,drumroll,echo,feedback?,footsteps,gunshot,heartbeat,horn?,laughter,laugh track,music,\
ringtone,siren,silence?,static,sound effect,thunder,voicemail,jump scare sound,theme music,theme song,upbeat music,white noise,wind chimes,dial tone,screams?,cheering,cheers?,\
air horn,ambience,backing track,beat drop,birds chirping,car alarm,choir music,crash?,dramatic sting,drone sound,explosion sound,fanfare,fire alarm,foghorn,gong,\
guitar riff,hold music,hubbub,jazz,jingle music,klaxon,knock?,knocking,lo-fi beat,lullaby,melody,morse code,mumbling,muzak,orchestra music,piano music,radio chatter,\
radio static,record scratch,rock music,smash?,snoring,sonar ping,soundtrack,static hiss,sting?,techno,text tone,tune?,voice-over,waltz,whispering,wolf whistle";
/// Things that happen loudly, in any form of the verb.
const LOUD: &str = "bang,bark,beep,blare,boom,buzz,chime,chirp,clang,clank,clatter,click,crackle,creak,crunch,ding,explode,fizz,groan,growl,gurgle,hiss,honk,howl,hum,jingle,meow,\
patter,rattle,ring,roar,rumble,rustle,scream,screech,shatter,shriek,sizzle,slam,splash,squawk,squeak,squeal,swish,tick,thud,thump,toll,trill,knock,crash,clap,snap,sputter,squelch,thwack,wail,whine,whir,whirr,whistle,whoop,\
whoosh,zap";

#[derive(Clone, Copy)]
pub struct Entry {
    pub category: &'static str,
    pub unsure: bool,
}

pub fn words() -> &'static HashMap<&'static str, Entry> {
    static MAP: OnceLock<HashMap<&'static str, Entry>> = OnceLock::new();
    MAP.get_or_init(|| {
        let lists = [
            ("extras", EXTRAS), ("animals", ANIMALS), ("sound", SOUNDS), ("effects", EFFECTS), ("wardrobe", WARDROBE), ("vehicles", VEHICLES), ("props", PROPS),
        ];
        let mut map = HashMap::new();
        for (category, list) in lists {
            for w in list.split(',') {
                let entry = Entry { category, unsure: w.ends_with('?') };
                map.entry(w.trim_end_matches('?')).or_insert(entry);
            }
        }
        map
    })
}

/// Whether any listed phrase of several words starts with this one.
pub fn begins(w: &str) -> bool {
    static FIRST: OnceLock<HashSet<&'static str>> = OnceLock::new();
    FIRST.get_or_init(|| words().keys().filter_map(|k| k.split_once(' ')).map(|k| k.0).collect()).contains(w)
}

/// A word's plain forms: "knives" gives "knive", "knife" and so on. The caller tries each.
pub fn singular(w: &str) -> Vec<String> {
    let mut out = vec![w.to_string()];
    if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        out.push(w[..w.len() - 1].into());
        if let Some(b) = w.strip_suffix("ies") {
            out.push(format!("{b}y"));
        } else if let Some(b) = w.strip_suffix("ves") {
            out.push(format!("{b}fe"));
            out.push(format!("{b}f"));
        } else if let Some(b) = w.strip_suffix("es") {
            out.push(b.into());
        }
    } else if let Some(b) = w.strip_suffix("men") {
        out.push(format!("{b}man"));
    }
    out
}

const ODD: &[(&str, &str)] = &[
    ("held", "hold"), ("took", "take"), ("taken", "take"), ("threw", "throw"), ("thrown", "throw"), ("caught", "catch"), ("wore", "wear"), ("worn", "wear"),
    ("rang", "ring"), ("rung", "ring"), ("ate", "eat"), ("drank", "drink"), ("wrote", "write"), ("swung", "swing"), ("slid", "slide"), ("brought", "bring"),
    ("ran", "run"), ("drove", "drive"), ("rode", "ride"), ("fled", "flee"), ("flew", "fly"), ("fell", "fall"), ("lit", "light"), ("wept", "weep"),
];

/// The base form of a verb if it is in the list, whatever its ending.
pub fn verb<'a>(w: &str, list: &[&'a str]) -> Option<&'a str> {
    let find = |b: &str| list.iter().find(|v| **v == b).copied();
    if let Some(v) = find(w).or_else(|| ODD.iter().find(|o| o.0 == w).and_then(|o| find(o.1))) {
        return Some(v);
    }
    let base = w.strip_suffix("ing").or(w.strip_suffix("ed")).or(w.strip_suffix("es")).or(w.strip_suffix('s'))?;
    let bytes = base.as_bytes();
    let double = bytes.len() > 2 && bytes[bytes.len() - 1] == bytes[bytes.len() - 2];
    find(base)
        .or_else(|| find(&format!("{base}e")))
        .or_else(|| w.strip_suffix('s').and_then(find))
        .or_else(|| base.strip_suffix('i').and_then(|b| find(&format!("{b}y"))))
        .or_else(|| double.then(|| find(&base[..base.len() - 1])).flatten())
}

pub fn loud() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| LOUD.split(',').collect())
}

pub const HANDLE: &[&str] = &[
    "grab", "pick", "pull", "hold", "clutch", "carry", "hand", "throw", "toss", "drop", "lift", "pocket", "unfold", "unwrap", "swing", "load", "snatch", "light",
    "raise", "wave", "twirl", "drag", "haul", "wield", "offer", "catch", "cradle", "sip", "chew", "sign", "unlock", "grip", "grasp", "fetch", "bring", "smash", "polish",
    "sharpen", "unbuckle", "unzip", "juggle", "swig", "pour", "stir", "assemble",
];
/// Verbs that end a noun phrase when nothing else does.
pub const ACT: &[&str] = &[
    "sit", "stand", "lie", "hang", "lean", "sleep", "wait", "watch", "land", "stop", "start", "turn", "drift", "roll", "float", "fall", "appear", "flutter", "shine", "glow", "flicker",
    "stick", "rest", "spin", "burn", "melt", "drip", "leak", "tap", "raise", "approach", "arrive", "leave", "pass", "cross", "block", "cover", "fill", "hit", "strike", "open", "close",
];
pub const WEAR: &[&str] = &["wear", "don"];

/// After a handling verb these are not things the props department brings.
pub const NOT_PROPS: &str = " hand hands arm arms leg legs foot feet head heads face eye eyes eyebrow eyebrows brow finger fingers thumb fist fists shoulder shoulders chin hair \
breath gaze voice nose mouth lip lips tongue tooth teeth knee knees neck back chest body weight self grin smile look glance shot moment second minute hour day night time times way ways \
one other others rest end edge side sides top bottom corner middle door doors window windows wall walls floor ceiling roof room rooms house home street road ground air sky sun moon light lights \
line lines word words story question answer idea attention subject truth secret conversation call silence pace step steps stairs breaths turn pose position stance deal party meeting \
fit weight balance interest heart hearts temper nerve nerves guard speed crowd audience them him her it everyone someone something nothing anything everything thing things bit piece pieces lot few \
handful half pair group couple tears tear point points level volume kid child baby man woman boy girl people person friend brother sister mother father son daughter dog cat trigger sleeve sleeves \
collar shadow figure silhouette view path field hill town village city building hallway corridor crowd year week month kind sort sense sound feeling mess smell size shape color \
colour style version copy layer drop sip bite puff gulp swig bow kiss hug wave wink shrug gesture frown sigh yell shout cry gasp whisper murmur sob giggle chuckle kick punch slap push pull run walk jump dance swim \
fall leap spin break chase fight war battle game plan trick joke lie dream nightmare secret mistake problem reason result change choice decision effort try clue hint sign? signal message plea warning threat \
dozen hundred thousand million couple series row stack pile heap line queue column patch stretch strip streak trail shaft beam ray blur flash flicker glimmer glow crack gap hole space clearing valley river lake sea \
ocean beach shore island forest wood? garden lawn yard park square alley avenue highway bridge tunnel tower castle church school hospital hotel station airport bar cafe restaurant shop store office \
hunch grudge favor favour habit routine custom chill shiver thrill panic rage fury frenzy hurry daze trance coma truck-load little big small large long short new old last first second third next previous half full empty \
bed-side while tad touch hair-breadth inch foot yard mile metre meter original suggestion memory name-check conversation control stare laugh scream nod chance job life lives death hope world mess space place spot name number stage show game card? place truth hands-on hello goodbye row ";

/// Words that end a noun phrase.
pub const STOP: &str = " a an the his her their its my your our this that these those some and or but nor so of in on at to from into onto with without over under between behind beside \
beneath above below through across against along around near by for as like than then while when where who which is are was were be been has have had does do did not no \
up down out off away back open shut inside outside upstairs downstairs again until before after toward towards past he she it they we you i him them us me if because just \
here there now only too also very already still ";
pub const LEAD: &str = " a an the his her their its my your our this that these those some another each every no one two three four five six seven eight nine ten several many few both ";
/// "gun shop" is a place, not a gun.
pub const PLACE: &str = " shop store park station yard factory room booth stop terminal lane crossing lot garage stand rack holder owner dealer driver house floor light track tracks \
game show business company counter door window edge side ";

pub fn has(list: &str, w: &str) -> bool {
    !w.contains(' ') && list.contains(&format!(" {w} "))
}
